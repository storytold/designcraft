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

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "file.exportIdml", "Export IDML…", [], None,
            "{path?, embedImages?: true} — writes an IDML package to `path`, or returns {base64} without a path; `warnings` names each image written as a link because the embedded-image limit was reached, and each Bounding Box crop of a PDF that can't be read, written with only its size, and says when hyphenation exceptions are not written and when next or previous page number markers are written as the current page number. An own-file path refuses with onDiskChanged if the disk contents changed, or diskVersionUnavailable when verification is unavailable; use a different path to keep the edits",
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
    let (bytes, warnings) = idml_bytes(doc, &opts)?;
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
/// document is a throwaway one (revert, a book's chapter, a page to place), so its files are not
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
    resolve_idml_postscript_fonts(&mut d, &imported.font_postscript, font_scope);
    resolve_pdf_crops(&mut d, &std::collections::HashMap::new());
    drop_default_densities(&mut d);
    Ok((d, imported.story_warnings))
}

/// [`import_idml_confined_report`] with each graphic read from a file linked to it
/// ([`designcraft_doc::Storage::Linked`]), as opening the package links them.
pub(crate) fn import_idml_linking(bytes: &[u8], package: Option<&std::path::Path>) -> designcraft_idml::Result<(Document, StoryWarnings)> {
    import_within(bytes, package, &std::collections::HashMap::new(), designcraft_doc::asset_data::MAX_LINKED_BYTES, false, 0)
        .map(|imported| (imported.document, imported.story_warnings))
}

/// The character that draws glyph `gid` of an available font `family` `style`, for a bullet IDML
/// stores as a glyph (#2620). None when that font isn't available: glyph ids belong to one font
/// file, so neither another style nor a substitute font may stand in. With no style named the
/// bullet is drawn in the paragraph's style, so every style of the family must agree.
pub(crate) fn glyph_char(family: &str, style: &str, gid: u32) -> Option<char> {
    glyph_char_in(0, family, style, gid)
}

/// Resolve IDML `Resources/Fonts.xml` `(FontFamily, FontStyleName)` pairs via their exact
/// `PostScriptName` (`nameID 6`) against `font_scope` + installed fonts so squashed or legacy
/// IDML family names (e.g. `FontFamily="TimesNewRoman"`, `PostScriptName="TimesNewRomanPSMT"`)
/// bind to the real font instead of silently falling back to `Source Sans 3`.
///
/// A pair is resolved as a whole, from the font the text had in the package: the paragraph's
/// style, then the run's character style, then the run's own values. A style or a run that
/// inherits half of its pair gets the other half written on it only where what it inherits
/// after the rewrite would no longer give that font.
fn resolve_idml_postscript_fonts(doc: &mut Document, font_postscript: &std::collections::HashMap<(String, String), String>, font_scope: u32) {
    if font_postscript.is_empty() {
        return;
    }
    let fonts = designcraft_fonts::FontDb::global().scoped(font_scope);
    let mut by_pair: std::collections::HashMap<(String, String), (String, String)> = std::collections::HashMap::new();
    let mut by_family: std::collections::HashMap<String, Option<String>> = std::collections::HashMap::new();
    for ((fam, style), ps) in font_postscript {
        // A family and style that already name a face (installed, or a document font of that
        // family) are drawn with it, as InDesign does: the PostScript name only rescues squashed
        // or legacy names. Remapping them anyway could trade a complete installed face for a
        // PDF subset in Document Fonts (`ABCDEF+Name`) whose unembedded glyphs are empty.
        if fonts.has_style(fam, style) {
            by_family
                .entry(fam.to_lowercase())
                .and_modify(|existing| {
                    if existing.as_ref().is_some_and(|e| !e.eq_ignore_ascii_case(fam)) {
                        *existing = None;
                    }
                })
                .or_insert(Some(fam.clone()));
            continue;
        }
        let Some((resolved_fam, resolved_style)) = fonts.postscript_face(ps) else {
            by_family.insert(fam.to_lowercase(), None);
            continue;
        };
        by_family
            .entry(fam.to_lowercase())
            .and_modify(|existing| {
                if existing.as_ref().is_some_and(|e| !e.eq_ignore_ascii_case(&resolved_fam)) {
                    *existing = None;
                }
            })
            .or_insert(Some(resolved_fam.clone()));
        if fam.eq_ignore_ascii_case(&resolved_fam) && style.eq_ignore_ascii_case(&resolved_style) {
            continue;
        }
        by_pair.insert((fam.to_lowercase(), style.to_lowercase()), (resolved_fam, resolved_style));
    }
    if by_pair.is_empty() {
        return;
    }
    let lookup_target = |fam: &str, style: &str| -> (String, String) {
        let fam_lower = fam.to_lowercase();
        let style_key = style.to_lowercase();
        if let Some((rf, rs)) = by_pair.get(&(fam_lower.clone(), style_key)) {
            (rf.clone(), rs.clone())
        } else if let Some(Some(rf)) = by_family.get(&fam_lower) {
            (rf.clone(), style.to_string())
        } else {
            (fam.to_string(), style.to_string())
        }
    };
    // A bullet, ruby or kenten font is a pair of its own, outside the text font's cascade.
    // For a bullet, an empty style ("") means the paragraph's own style, so only its family is
    // resolved; a style left to inheritance (`None`) stays so.
    let resolve_bullet = |family: &mut Option<String>, style: &mut Option<String>| {
        let Some(fam) = family.as_deref() else { return };
        let named = style.as_deref().filter(|s| !s.trim().is_empty());
        let (rf, rs) = lookup_target(fam, named.unwrap_or(if style.is_some() { "" } else { "Regular" }));
        let keep_style = style.is_none() || (named.is_none() && rs.is_empty());
        *family = Some(rf);
        if !keep_style {
            *style = Some(rs);
        }
    };
    // For ruby and kenten, an empty or absent style on a paragraph or run resolves as "Regular"
    // when no inherited style supplies one, whereas an absent style on a character style is
    // deferred to the run cascade (`default_style = None`) so paragraph inheritance (e.g. Bold)
    // is preserved. `None` is preserved only when the resolved style is still open or matches
    // what auxiliary inheritance + `default_style` supplies after rewriting.
    let resolve_aux =
        |family: &mut Option<String>, style: &mut Option<String>, orig: FontPair<'_>, new: FontPair<'_>, default_style: Option<&str>| {
            let Some(eff_fam) = family.as_deref().or(orig.0) else { return };
            let named = style.as_deref().filter(|s| !s.trim().is_empty());
            let own_style = named.or_else(|| style.is_some().then_some("Regular"));
            let eff_style = own_style.or_else(|| orig.1.filter(|s| !s.trim().is_empty())).or(default_style);
            let (rf, rs) = lookup_target(eff_fam, eff_style.unwrap_or("Regular"));
            let after_style = new.1.map(|s| if s.trim().is_empty() { "Regular" } else { s }).or(default_style);
            let style_matches_inherited = after_style.is_some_and(|a| rs.eq_ignore_ascii_case(a));
            let keep_style = (style.is_none() && (eff_style.is_none() || style_matches_inherited))
                || (style.is_some() && named.is_none() && rs.eq_ignore_ascii_case("Regular"));
            if family.is_some() || new.0 != Some(rf.as_str()) {
                *family = Some(rf);
            }
            if !keep_style {
                *style = Some(rs);
            }
        };
    // Gives a style or a run the family and style of its own with which the cascade resolves to
    // the pair its original effective pair maps to. `orig` is the pair it inherited before
    // anything was rewritten and `new` the pair it inherits now. `default_style` is the style in
    // effect when none is named anywhere: None where that depends on the text the style is used
    // on (a character style), so that no style is chosen for it here.
    let rewrite_inherited =
        |own_fam: &mut Option<String>, own_style: &mut Option<String>, orig: FontPair<'_>, new: FontPair<'_>, default_style: Option<&str>| {
            let Some(eff_fam) = own_fam.as_deref().or(orig.0) else {
                return;
            };
            let eff_style = own_style.as_deref().or(orig.1).or(default_style);
            let (target_fam, target_style) = lookup_target(eff_fam, eff_style.unwrap_or("Regular"));
            let style_differs = eff_style.is_some() && new.1.or(default_style) != Some(target_style.as_str());
            if own_fam.is_some() || new.0 != Some(target_fam.as_str()) {
                *own_fam = Some(target_fam);
            }
            if own_style.is_some() || style_differs {
                *own_style = Some(target_style);
            }
        };
    let resolve_str = |family: &mut String, style: &mut String| {
        if family.is_empty() {
            return;
        }
        let (rf, rs) = lookup_target(family, if style.is_empty() { "Regular" } else { style });
        *family = rf;
        if !style.is_empty() || !rs.eq_ignore_ascii_case("Regular") {
            *style = rs;
        }
    };
    let resolve_aux_char_attrs = |c: &mut designcraft_doc::CharAttrs,
                                  orig_k: FontPair<'_>,
                                  new_k: FontPair<'_>,
                                  orig_r: FontPair<'_>,
                                  new_r: FontPair<'_>,
                                  default_style: Option<&str>| {
        resolve_aux(&mut c.kenten_font, &mut c.kenten_font_style, orig_k, new_k, default_style);
        resolve_aux(&mut c.ruby_font, &mut c.ruby_font_style, orig_r, new_r, default_style);
    };
    let resolve_para_attrs = |p: &mut designcraft_doc::ParaAttrs| {
        resolve_bullet(&mut p.bullet_font, &mut p.bullet_font_style);
    };

    let styles = std::sync::Arc::make_mut(&mut doc.styles);
    let orig_bullet = bullet_fonts(styles);
    // The chains as they were, so that a pair is resolved from what the package said and not
    // from a parent style already rewritten.
    let orig_para = style_fonts(styles.paragraph.iter().map(|s| (s.name.as_str(), s.based_on.as_deref(), &s.chars)));
    let mut orig_char = style_fonts(styles.character.iter().map(|s| (s.name.as_str(), s.based_on.as_deref(), &s.chars)));
    let orig_kenten_para = style_fonts_by(styles.paragraph.iter().map(|s| (s.name.as_str(), s.based_on.as_deref(), &s.chars)), |c| {
        (&c.kenten_font, &c.kenten_font_style)
    });
    let mut orig_kenten_char = style_fonts_by(styles.character.iter().map(|s| (s.name.as_str(), s.based_on.as_deref(), &s.chars)), |c| {
        (&c.kenten_font, &c.kenten_font_style)
    });
    let orig_ruby_para =
        style_fonts_by(styles.paragraph.iter().map(|s| (s.name.as_str(), s.based_on.as_deref(), &s.chars)), |c| (&c.ruby_font, &c.ruby_font_style));
    let mut orig_ruby_char =
        style_fonts_by(styles.character.iter().map(|s| (s.name.as_str(), s.based_on.as_deref(), &s.chars)), |c| (&c.ruby_font, &c.ruby_font_style));

    // Resolve parent styles before children (topological order, cycle-safe) so each child reads
    // the actual rewritten parent fields rather than a prediction.
    let (para_idx, para_order) = topo_style_order(styles.paragraph.iter().map(|s| (s.name.as_str(), s.based_on.as_deref())));
    for &idx in &para_order {
        let based_on = styles.paragraph[idx].based_on.clone();
        let orig = based_on_fonts(&orig_para, based_on.as_deref());
        let new = resolved_based_on(
            &styles.paragraph,
            &para_idx,
            based_on.as_deref(),
            |s| s.based_on.as_deref(),
            |s| (&s.chars.font_family, &s.chars.font_style),
        );
        let orig_k = based_on_fonts(&orig_kenten_para, based_on.as_deref());
        let new_k = resolved_based_on(
            &styles.paragraph,
            &para_idx,
            based_on.as_deref(),
            |s| s.based_on.as_deref(),
            |s| (&s.chars.kenten_font, &s.chars.kenten_font_style),
        );
        let orig_r = based_on_fonts(&orig_ruby_para, based_on.as_deref());
        let new_r = resolved_based_on(
            &styles.paragraph,
            &para_idx,
            based_on.as_deref(),
            |s| s.based_on.as_deref(),
            |s| (&s.chars.ruby_font, &s.chars.ruby_font_style),
        );
        let s = &mut styles.paragraph[idx];
        // Text with no style named anywhere is Regular.
        rewrite_inherited(&mut s.chars.font_family, &mut s.chars.font_style, orig, (new.0.as_deref(), new.1.as_deref()), Some("Regular"));
        resolve_aux_char_attrs(
            &mut s.chars,
            orig_k,
            (new_k.0.as_deref(), new_k.1.as_deref()),
            orig_r,
            (new_r.0.as_deref(), new_r.1.as_deref()),
            Some("Regular"),
        );
        resolve_para_attrs(&mut s.para);
    }

    let (char_idx, char_order) = topo_style_order(styles.character.iter().map(|s| (s.name.as_str(), s.based_on.as_deref())));
    for idx in char_order {
        let based_on = styles.character[idx].based_on.clone();
        let orig = based_on_fonts(&orig_char, based_on.as_deref());
        let new = resolved_based_on(
            &styles.character,
            &char_idx,
            based_on.as_deref(),
            |s| s.based_on.as_deref(),
            |s| (&s.chars.font_family, &s.chars.font_style),
        );
        let orig_k = based_on_fonts(&orig_kenten_char, based_on.as_deref());
        let new_k = resolved_based_on(
            &styles.character,
            &char_idx,
            based_on.as_deref(),
            |s| s.based_on.as_deref(),
            |s| (&s.chars.kenten_font, &s.chars.kenten_font_style),
        );
        let orig_r = based_on_fonts(&orig_ruby_char, based_on.as_deref());
        let new_r = resolved_based_on(
            &styles.character,
            &char_idx,
            based_on.as_deref(),
            |s| s.based_on.as_deref(),
            |s| (&s.chars.ruby_font, &s.chars.ruby_font_style),
        );
        let s = &mut styles.character[idx];
        // A character style that names no style takes the paragraph's, which each run settles.
        rewrite_inherited(&mut s.chars.font_family, &mut s.chars.font_style, orig, (new.0.as_deref(), new.1.as_deref()), None);
        resolve_aux_char_attrs(
            &mut s.chars,
            orig_k,
            (new_k.0.as_deref(), new_k.1.as_deref()),
            orig_r,
            (new_r.0.as_deref(), new_r.1.as_deref()),
            None,
        );
    }
    for cf in &mut styles.composite_fonts {
        for e in &mut cf.entries {
            resolve_str(&mut e.family, &mut e.style);
        }
    }

    // Keep automatic-style (drop-cap, nested, GREP) font compensation tied to the automatic rule
    // via a dedicated character style rather than writing permanent local overrides onto runs.
    let mut existing_char_names: std::collections::HashSet<String> = styles.character.iter().map(|s| s.name.clone()).collect();
    let mut dedicated_cache: std::collections::HashMap<
        (String, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>),
        String,
    > = std::collections::HashMap::new();
    let mut dedicated_origin: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let rew_para = style_fonts(styles.paragraph.iter().map(|s| (s.name.as_str(), s.based_on.as_deref(), &s.chars)));
    let mut rew_char = style_fonts(styles.character.iter().map(|s| (s.name.as_str(), s.based_on.as_deref(), &s.chars)));
    let rew_kenten_para = style_fonts_by(styles.paragraph.iter().map(|s| (s.name.as_str(), s.based_on.as_deref(), &s.chars)), |c| {
        (&c.kenten_font, &c.kenten_font_style)
    });
    let mut rew_kenten_char = style_fonts_by(styles.character.iter().map(|s| (s.name.as_str(), s.based_on.as_deref(), &s.chars)), |c| {
        (&c.kenten_font, &c.kenten_font_style)
    });
    let rew_ruby_para =
        style_fonts_by(styles.paragraph.iter().map(|s| (s.name.as_str(), s.based_on.as_deref(), &s.chars)), |c| (&c.ruby_font, &c.ruby_font_style));
    let mut rew_ruby_char =
        style_fonts_by(styles.character.iter().map(|s| (s.name.as_str(), s.based_on.as_deref(), &s.chars)), |c| (&c.ruby_font, &c.ruby_font_style));

    let pair_diff = |orig_p: FontPair<'_>, new_p: FontPair<'_>, orig_c: FontPair<'_>, new_c: FontPair<'_>| -> (Option<String>, Option<String>) {
        let eff_fam = orig_c.0.or(orig_p.0);
        let Some(fam) = eff_fam else { return (None, None) };
        let eff_style = orig_c.1.or(orig_p.1).unwrap_or("Regular");
        let (rf, rs) = lookup_target(fam, eff_style);
        let cur_fam = new_c.0.or(new_p.0);
        let cur_style = new_c.1.or(new_p.1).unwrap_or("Regular");
        let need_fam = (cur_fam != Some(rf.as_str())).then_some(rf);
        let need_style = (!cur_style.eq_ignore_ascii_case(&rs)).then_some(rs);
        (need_fam, need_style)
    };

    fn aux_pair(p: FontPair<'_>) -> FontPair<'_> {
        (p.0, p.1.map(|s| if s.trim().is_empty() { "Regular" } else { s }))
    }

    let rew_bullet = bullet_fonts(styles);

    let mut compensate_rule = |rule_style: &str,
                               context_label: &str,
                               // A bullet's own font (before and after the rewrite), over its character style.
                               bullet: Option<(FontPair<'_>, FontPair<'_>)>,
                               orig_p: FontPair<'_>,
                               new_p: FontPair<'_>,
                               orig_pk: FontPair<'_>,
                               new_pk: FontPair<'_>,
                               orig_pr: FontPair<'_>,
                               new_pr: FontPair<'_>|
     -> String {
        if rule_style.is_empty() || rule_style == designcraft_doc::NO_CHAR_STYLE {
            return rule_style.to_string();
        }
        let base_name = dedicated_origin.get(rule_style).cloned().unwrap_or_else(|| rule_style.to_string());
        let (orig_b, new_b) = bullet.unwrap_or_default();
        let under_bullet = |b: FontPair<'_>, c: FontPair<'_>| -> (Option<String>, Option<String>) {
            (b.0.or(c.0).map(str::to_string), b.1.or(c.1).map(str::to_string))
        };
        let orig_c = under_bullet(orig_b, chain_fonts(&orig_char, &base_name, STYLE_CHAIN_DEPTH));
        let new_c = under_bullet(new_b, chain_fonts(&rew_char, &base_name, STYLE_CHAIN_DEPTH));
        let (ff, fs) = pair_diff(orig_p, new_p, (orig_c.0.as_deref(), orig_c.1.as_deref()), (new_c.0.as_deref(), new_c.1.as_deref()));
        // What the bullet font sets, no character style can change.
        let (ff, fs) = (ff.filter(|_| new_b.0.is_none()), fs.filter(|_| new_b.1.is_none()));
        let (kf, ks) = pair_diff(
            aux_pair(orig_pk),
            aux_pair(new_pk),
            aux_pair(chain_fonts(&orig_kenten_char, &base_name, STYLE_CHAIN_DEPTH)),
            aux_pair(chain_fonts(&rew_kenten_char, &base_name, STYLE_CHAIN_DEPTH)),
        );
        let (rf, rs) = pair_diff(
            aux_pair(orig_pr),
            aux_pair(new_pr),
            aux_pair(chain_fonts(&orig_ruby_char, &base_name, STYLE_CHAIN_DEPTH)),
            aux_pair(chain_fonts(&rew_ruby_char, &base_name, STYLE_CHAIN_DEPTH)),
        );
        if ff.is_none() && fs.is_none() && kf.is_none() && ks.is_none() && rf.is_none() && rs.is_none() {
            return base_name;
        }
        let key = (base_name.clone(), ff.clone(), fs.clone(), kf.clone(), ks.clone(), rf.clone(), rs.clone());
        if let Some(cached) = dedicated_cache.get(&key) {
            return cached.clone();
        }
        let chars = designcraft_doc::CharAttrs {
            font_family: ff.clone(),
            font_style: fs.clone(),
            kenten_font: kf.clone(),
            kenten_font_style: ks.clone(),
            ruby_font: rf.clone(),
            ruby_font_style: rs.clone(),
            ..Default::default()
        };
        let based_on = Some(base_name.clone());
        let mut candidate = format!("{base_name} ({context_label})");
        let mut n = 2usize;
        // An earlier import's stand-in of the same definition, back from a file, serves again.
        let mut reused = false;
        while !existing_char_names.insert(candidate.clone()) {
            reused = styles.character.iter().any(|c| c.name == candidate && c.based_on == based_on && c.chars == chars);
            if reused {
                break;
            }
            candidate = format!("{base_name} ({context_label} {n})");
            n += 1;
        }
        // The stand-in's own entries hold what its whole chain gives: a walk from it would stop
        // one short of the root when the source style is at the chain limit.
        let flat = |fonts: &StyleFonts, over: (Option<&String>, Option<&String>)| {
            let (family, style) = chain_fonts(fonts, &base_name, STYLE_CHAIN_DEPTH);
            (None, over.0.map(String::as_str).or(family).map(str::to_string), over.1.map(String::as_str).or(style).map(str::to_string))
        };
        // A reused stand-in already has its own original fonts, which text naming it was drawn in.
        let orig_entries =
            (!reused).then(|| (flat(&orig_char, (None, None)), flat(&orig_kenten_char, (None, None)), flat(&orig_ruby_char, (None, None))));
        let rew_c_entry = flat(&rew_char, (ff.as_ref(), fs.as_ref()));
        let rew_kc_entry = flat(&rew_kenten_char, (kf.as_ref(), ks.as_ref()));
        let rew_rc_entry = flat(&rew_ruby_char, (rf.as_ref(), rs.as_ref()));
        if let Some((c, kenten, ruby)) = orig_entries {
            orig_char.insert(candidate.clone(), c);
            orig_kenten_char.insert(candidate.clone(), kenten);
            orig_ruby_char.insert(candidate.clone(), ruby);
        }
        rew_char.insert(candidate.clone(), rew_c_entry);
        rew_kenten_char.insert(candidate.clone(), rew_kc_entry);
        rew_ruby_char.insert(candidate.clone(), rew_rc_entry);
        if !reused {
            styles.character.push(designcraft_doc::CharacterStyle { name: candidate.clone(), based_on, chars, shortcut: String::new() });
        }
        styles.stand_ins.insert(candidate.clone());
        dedicated_cache.insert(key, candidate.clone());
        dedicated_origin.insert(candidate.clone(), base_name);
        candidate
    };

    // Each paragraph style compensates the rules in effect for it, its own or inherited, for its
    // own fonts. Parents go first, so they name the dedicated styles a family shares.
    for &idx in &para_order {
        let name = styles.paragraph[idx].name.clone();
        let mut rules = designcraft_doc::ParaAttrs::default();
        for p in designcraft_doc::Styles::para_chain_by(&name, |n| para_idx.get(n).and_then(|&i| styles.paragraph.get(i))) {
            rules.merge(&p.para);
        }
        let orig_p = chain_fonts(&orig_para, &name, STYLE_CHAIN_DEPTH);
        let new_p = chain_fonts(&rew_para, &name, STYLE_CHAIN_DEPTH);
        let orig_pk = chain_fonts(&orig_kenten_para, &name, STYLE_CHAIN_DEPTH);
        let new_pk = chain_fonts(&rew_kenten_para, &name, STYLE_CHAIN_DEPTH);
        let orig_pr = chain_fonts(&orig_ruby_para, &name, STYLE_CHAIN_DEPTH);
        let new_pr = chain_fonts(&rew_ruby_para, &name, STYLE_CHAIN_DEPTH);
        let bullet = (bullet_override(&orig_bullet, &name), bullet_override(&rew_bullet, &name));
        let mut names = designcraft_doc::RuleNames::default();
        let mut compensate = |rule: &String, bullet: Option<(FontPair<'_>, FontPair<'_>)>| {
            (rule.clone(), compensate_rule(rule, &name, bullet, orig_p, new_p, orig_pk, new_pk, orig_pr, new_pr))
        };
        let chars = rules.drop_cap_style.iter().chain(&rules.number_char_style);
        let chars = chars.chain(rules.nested_styles.iter().flatten().map(|r| &r.style));
        let chars = chars.chain(rules.grep_styles.iter().flatten().map(|r| &r.style));
        let chars = chars.chain(rules.nested_line_styles.iter().flatten().map(|r| &r.style));
        names.chars.extend(chars.map(|r| compensate(r, None)));
        names.bullet.extend(rules.bullet_char_style.iter().map(|r| compensate(r, Some(bullet))));
        if names != designcraft_doc::RuleNames::default() {
            styles.rule_names.insert(name.clone(), names);
        }
    }
    // A paragraph's own bullet, number and nested-line rules are compensated too: unlike its
    // other rules, no run takes their fonts.
    let mut rewrite_local_rules = |st: &mut designcraft_doc::Story| {
        for p in &mut st.paras {
            if p.para.bullet_char_style.is_none() && p.para.number_char_style.is_none() && p.para.nested_line_styles.is_none() {
                continue;
            }
            let local = p.para.clone();
            let mut resolved = local.clone();
            resolve_para_attrs(&mut resolved);
            // The paragraph's own character attributes over its style's fonts.
            let over = |f: &'_ Option<String>, s: &'_ Option<String>, under: FontPair<'_>| {
                (f.clone().or(under.0.map(str::to_string)), s.clone().or(under.1.map(str::to_string)))
            };
            let c = &p.chars;
            let name = p.style.as_str();
            let orig_p = over(&c.font_family, &c.font_style, chain_fonts(&orig_para, name, STYLE_CHAIN_DEPTH));
            let new_p = over(&c.font_family, &c.font_style, chain_fonts(&rew_para, name, STYLE_CHAIN_DEPTH));
            let orig_pk = over(&c.kenten_font, &c.kenten_font_style, chain_fonts(&orig_kenten_para, name, STYLE_CHAIN_DEPTH));
            let new_pk = over(&c.kenten_font, &c.kenten_font_style, chain_fonts(&rew_kenten_para, name, STYLE_CHAIN_DEPTH));
            let orig_pr = over(&c.ruby_font, &c.ruby_font_style, chain_fonts(&orig_ruby_para, name, STYLE_CHAIN_DEPTH));
            let new_pr = over(&c.ruby_font, &c.ruby_font_style, chain_fonts(&rew_ruby_para, name, STYLE_CHAIN_DEPTH));
            let bullet = (local_bullet_override(&local, &orig_bullet, name), local_bullet_override(&resolved, &rew_bullet, name));
            fn borrow(p: &(Option<String>, Option<String>)) -> FontPair<'_> {
                (p.0.as_deref(), p.1.as_deref())
            }
            let mut compensate = |rule: &mut String, bullet: Option<(FontPair<'_>, FontPair<'_>)>| {
                *rule = compensate_rule(
                    rule,
                    name,
                    bullet,
                    borrow(&orig_p),
                    borrow(&new_p),
                    borrow(&orig_pk),
                    borrow(&new_pk),
                    borrow(&orig_pr),
                    borrow(&new_pr),
                );
            };
            p.para.bullet_char_style.iter_mut().for_each(|r| compensate(r, Some(bullet)));
            p.para.number_char_style.iter_mut().for_each(|r| compensate(r, None));
            p.para.nested_line_styles.iter_mut().flatten().for_each(|r| compensate(&mut r.style, None));
        }
    };
    for st in doc.stories.values_mut() {
        std::sync::Arc::make_mut(st).for_each_text_mut(&mut rewrite_local_rules);
    }

    styles.prune_rule_names();

    // The chains as they are now: what a run inherits is read from them, not predicted.
    let new_para = rew_para;
    let new_char = rew_char;
    let new_kenten_para = rew_kenten_para;
    let new_kenten_char = rew_kenten_char;
    let new_ruby_para = rew_ruby_para;
    let new_ruby_char = rew_ruby_char;
    let styles = &doc.styles;
    let mut rewrite_story = |st: &mut designcraft_doc::Story| {
        // A paragraph runs to the start of the next, so its return is its own.
        let para_ranges = st.para_ranges();
        let para_overlays = |pi: usize| -> (Vec<(std::ops::Range<usize>, String)>, Vec<(usize, Vec<usize>)>) {
            let Some(range) = para_ranges.get(pi) else { return (Vec::new(), Vec::new()) };
            let Some(p) = st.paras.get(pi) else { return (Vec::new(), Vec::new()) };
            let pp = styles.resolve_para(p).0;
            if pp.nested_styles.is_empty() && pp.grep_styles.is_empty() && pp.drop_cap_style.is_empty() {
                return (Vec::new(), Vec::new());
            }
            let overlays = designcraft_compose::paragraph_style_overlays(&st.text, range.clone(), &pp, st.vertical);
            if overlays.is_empty() {
                return (Vec::new(), Vec::new());
            }
            let bands = designcraft_compose::overlay_bands(&overlays);
            (overlays, bands)
        };
        let mut runs: Vec<designcraft_doc::CharRun> = Vec::with_capacity(st.chars.len());
        let (mut pos, mut pi) = (0usize, 0usize);
        let (mut overlays, mut bands) = para_overlays(0);
        for mut run in std::mem::take(&mut st.chars) {
            // A run is resolved paragraph by paragraph (and per automatic character-style overlay
            // band): a family written for one stretch must not reach the next.
            let first = runs.len();
            let mut left = run.len;
            loop {
                while para_ranges.get(pi + 1).is_some_and(|next| pos >= next.start) {
                    pi += 1;
                    (overlays, bands) = para_overlays(pi);
                }
                let para_end = para_ranges.get(pi + 1).map_or(pos + left, |next| next.start);
                let (next_cut, covering) = if overlays.is_empty() {
                    (para_end, &[][..])
                } else {
                    let k = bands.partition_point(|(at, _)| *at <= pos).saturating_sub(1);
                    let to = bands.get(k + 1).map_or(para_end, |(next, _)| (*next).min(para_end));
                    let cov = bands.get(k).map_or(&[][..], |(_, c)| &c[..]);
                    (to, cov)
                };
                let len = left.min(next_cut - pos);
                let mut format = if len == left { std::mem::take(&mut run.format) } else { run.format.clone() };
                let para_style = st.paras.get(pi).map_or("", |p| p.style.as_str());
                let orig = overlay_run_fonts(&orig_para, &orig_char, para_style, &overlays, covering, &format.style);
                let new = overlay_run_fonts(&new_para, &new_char, para_style, &overlays, covering, &format.style);
                rewrite_inherited(&mut format.over.font_family, &mut format.over.font_style, orig, new, Some("Regular"));
                let orig_k = overlay_run_fonts(&orig_kenten_para, &orig_kenten_char, para_style, &overlays, covering, &format.style);
                let new_k = overlay_run_fonts(&new_kenten_para, &new_kenten_char, para_style, &overlays, covering, &format.style);
                let orig_r = overlay_run_fonts(&orig_ruby_para, &orig_ruby_char, para_style, &overlays, covering, &format.style);
                let new_r = overlay_run_fonts(&new_ruby_para, &new_ruby_char, para_style, &overlays, covering, &format.style);
                resolve_aux_char_attrs(&mut format.over, orig_k, new_k, orig_r, new_r, Some("Regular"));
                // The parts of a run that came out alike stay one run.
                let same_run = runs.len() > first;
                match runs.last_mut() {
                    Some(prev) if same_run && prev.format == format => prev.len += len,
                    _ => runs.push(designcraft_doc::CharRun { len, format }),
                }
                pos += len;
                left -= len;
                if left == 0 {
                    break;
                }
            }
        }
        st.chars = runs;
        for p in &mut st.paras {
            resolve_para_attrs(&mut p.para);
            let orig_k = chain_fonts(&orig_kenten_para, &p.style, STYLE_CHAIN_DEPTH);
            let new_k = chain_fonts(&new_kenten_para, &p.style, STYLE_CHAIN_DEPTH);
            let orig_r = chain_fonts(&orig_ruby_para, &p.style, STYLE_CHAIN_DEPTH);
            let new_r = chain_fonts(&new_ruby_para, &p.style, STYLE_CHAIN_DEPTH);
            resolve_aux_char_attrs(&mut p.chars, orig_k, new_k, orig_r, new_r, Some("Regular"));
        }
    };
    for st in doc.stories.values_mut() {
        std::sync::Arc::make_mut(st).for_each_text_mut(&mut rewrite_story);
    }
}

/// A style's Based On parent, then the font family and the font style it sets itself.
type StyleFonts = std::collections::HashMap<String, (Option<String>, Option<String>, Option<String>)>;

/// A font family and style, each None where nothing sets it.
type FontPair<'a> = (Option<&'a str>, Option<&'a str>);

/// How many styles of a Based On chain text resolves through, the style it is in included
/// (`MAX_DEPTH` of [`designcraft_doc::Styles`]' chains). A font set further up does not reach
/// the text, so it is not resolved for it either.
const STYLE_CHAIN_DEPTH: usize = 32;

/// The fonts of styles (name, Based On, character attributes) by name: the first of a name, as
/// a chain finds it.
fn style_fonts<'a>(styles: impl Iterator<Item = (&'a str, Option<&'a str>, &'a designcraft_doc::CharAttrs)>) -> StyleFonts {
    style_fonts_by(styles, |c| (&c.font_family, &c.font_style))
}

fn style_fonts_by<'a>(
    styles: impl Iterator<Item = (&'a str, Option<&'a str>, &'a designcraft_doc::CharAttrs)>,
    pair: impl Fn(&designcraft_doc::CharAttrs) -> (&Option<String>, &Option<String>),
) -> StyleFonts {
    let mut fonts = StyleFonts::new();
    for (name, based_on, chars) in styles {
        let (f, s) = pair(chars);
        fonts.entry(name.to_string()).or_insert_with(|| (based_on.map(str::to_string), f.clone(), s.clone()));
    }
    fonts
}

/// The bullet font and style in effect for each paragraph style, empty where none is.
fn bullet_fonts(styles: &designcraft_doc::Styles) -> std::collections::HashMap<String, (String, String)> {
    let index = styles.para_index();
    index
        .keys()
        .map(|&name| {
            let chain = designcraft_doc::Styles::para_chain_by(name, |n| index.get(n).copied());
            let family = chain.iter().rev().find_map(|s| s.para.bullet_font.clone()).unwrap_or_default();
            let style = chain.iter().rev().find_map(|s| s.para.bullet_font_style.clone()).unwrap_or_default();
            (name.to_string(), (family, style))
        })
        .collect()
}

/// The pair paragraph style `name`'s bullet font puts over the label's, as compose does: the font
/// if one is set, and with it the style if one is set.
fn bullet_override<'a>(fonts: &'a std::collections::HashMap<String, (String, String)>, name: &str) -> FontPair<'a> {
    match fonts.get(name) {
        Some((family, style)) if !family.is_empty() => (Some(family), Some(style.as_str()).filter(|s| !s.is_empty())),
        _ => (None, None),
    }
}

/// [`bullet_override`] for a paragraph whose own attributes `local` sit over style `name`'s.
fn local_bullet_override<'a>(
    local: &'a designcraft_doc::ParaAttrs,
    fonts: &'a std::collections::HashMap<String, (String, String)>,
    name: &str,
) -> FontPair<'a> {
    let of_style = fonts.get(name);
    let family = local.bullet_font.as_deref().or(of_style.map(|f| f.0.as_str())).filter(|f| !f.is_empty());
    let style = local.bullet_font_style.as_deref().or(of_style.map(|f| f.1.as_str())).filter(|s| !s.is_empty());
    (family, family.and(style))
}

/// The font family and style the Based On chain from style `start` gives, the nearest style that
/// sets each: at most `depth` styles, stopping at a missing style or one seen before, as the
/// chains of [`designcraft_doc::Styles`] do.
fn chain_fonts<'a>(fonts: &'a StyleFonts, start: &str, depth: usize) -> FontPair<'a> {
    let (mut family, mut style) = (None, None);
    let mut seen = std::collections::HashSet::new();
    let mut cur = Some(start);
    while let Some(name) = cur {
        if seen.len() >= depth || !seen.insert(name) {
            break;
        }
        let Some((based_on, f, s)) = fonts.get(name) else { break };
        family = family.or(f.as_deref());
        style = style.or(s.as_deref());
        if family.is_some() && style.is_some() {
            break;
        }
        cur = based_on.as_deref();
    }
    (family, style)
}

/// What a style's Based On chain gives it. The style itself is one of the styles its text
/// resolves through, so the chain above it is one shorter.
fn based_on_fonts<'a>(fonts: &'a StyleFonts, based_on: Option<&str>) -> FontPair<'a> {
    based_on.map(|parent| chain_fonts(fonts, parent, STYLE_CHAIN_DEPTH - 1)).unwrap_or_default()
}

/// First-occurrence index map and parent-before-child topological order for a style list.
/// Cycles are broken safely so every index appears once.
fn topo_style_order<'a>(styles: impl Iterator<Item = (&'a str, Option<&'a str>)>) -> (std::collections::HashMap<String, usize>, Vec<usize>) {
    let entries: Vec<(&str, Option<&str>)> = styles.collect();
    let mut name_to_idx = std::collections::HashMap::with_capacity(entries.len());
    for (i, (name, _)) in entries.iter().enumerate() {
        name_to_idx.entry((*name).to_string()).or_insert(i);
    }
    let mut state = vec![0u8; entries.len()];
    let mut order = Vec::with_capacity(entries.len());
    let mut stack = Vec::new();
    for start in 0..entries.len() {
        if state[start] != 0 {
            continue;
        }
        stack.push((start, false));
        while let Some((i, post)) = stack.pop() {
            if post {
                if state[i] == 1 {
                    state[i] = 2;
                    order.push(i);
                }
                continue;
            }
            if state[i] != 0 {
                continue;
            }
            state[i] = 1;
            stack.push((i, true));
            if let Some(parent) = entries[i].1
                && let Some(&p_idx) = name_to_idx.get(parent)
                && state[p_idx] == 0
            {
                stack.push((p_idx, false));
            }
        }
    }
    (name_to_idx, order)
}

/// Reads the actual rewritten `(family, style)` inherited through `based_on` from `styles`.
fn resolved_based_on<T>(
    styles: &[T],
    name_to_idx: &std::collections::HashMap<String, usize>,
    based_on: Option<&str>,
    parent: impl Fn(&T) -> Option<&str>,
    pair: impl Fn(&T) -> (&Option<String>, &Option<String>),
) -> (Option<String>, Option<String>) {
    let (mut family, mut style) = (None, None);
    let mut seen = std::collections::HashSet::new();
    let mut cur = based_on;
    while let Some(name) = cur {
        if seen.len() >= STYLE_CHAIN_DEPTH - 1 || !seen.insert(name) {
            break;
        }
        let Some(&idx) = name_to_idx.get(name) else { break };
        let (f, s) = pair(&styles[idx]);
        if family.is_none() {
            family = f.clone();
        }
        if style.is_none() {
            style = s.clone();
        }
        if family.is_some() && style.is_some() {
            break;
        }
        cur = parent(&styles[idx]);
    }
    (family, style)
}

/// What a run inherits: its paragraph's style, under any covering automatic character-style
/// overlays (in application order), under its own character style.
fn overlay_run_fonts<'a>(
    para: &'a StyleFonts,
    character: &'a StyleFonts,
    para_style: &str,
    overlays: &[(std::ops::Range<usize>, String)],
    covering: &[usize],
    char_style: &str,
) -> FontPair<'a> {
    let mut pair = chain_fonts(para, para_style, STYLE_CHAIN_DEPTH);
    for &i in covering {
        if let Some((_, st)) = overlays.get(i) {
            let ov = chain_fonts(character, st, STYLE_CHAIN_DEPTH);
            pair = (ov.0.or(pair.0), ov.1.or(pair.1));
        }
    }
    let ch = chain_fonts(character, char_style, STYLE_CHAIN_DEPTH);
    (ch.0.or(pair.0), ch.1.or(pair.1))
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
    import_report_with_previews(bytes, package, &std::collections::HashMap::new()).map(|(document, warnings, _)| (document, warnings))
}

/// [`import_report`], showing `previews` (graphic `Self` → image) for linked files that can't be read.
fn import_report_with_previews(
    bytes: &[u8],
    package: Option<&std::path::Path>,
    previews: &std::collections::HashMap<String, std::sync::Arc<Vec<u8>>>,
) -> Result<(Document, Vec<String>, std::collections::HashMap<String, designcraft_doc::StoryId>)> {
    import_within(bytes, package, previews, designcraft_doc::asset_data::MAX_LINKED_BYTES, false, 0)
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
) -> designcraft_idml::Result<Within> {
    crate::asset_io::install();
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
    let designcraft_idml::Imported { mut document, warnings, story_ids, font_postscript, story_warnings, .. } = designcraft_idml::import_idml_linked(
        bytes,
        &read,
        previews,
        &|family, style, gid| glyph_char_in(font_scope, family, style, gid),
        &link_asset,
    )?;
    resolve_idml_postscript_fonts(&mut document, &font_postscript, font_scope);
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
        s.doc_mut()?.disk_version = Some(disk_version);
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
    // The package's fonts first: a bullet stored as a glyph of a font it ships is read from it.
    let (fonts, faces, font_warnings) = match package.and_then(std::path::Path::to_str) {
        Some(path) => super::file::document_fonts(path),
        None => (None, 0, Vec::new()),
    };
    let font_scope = fonts.as_ref().map_or(0, |scope| scope.0);
    let Within { document: mut d, warnings: import_warnings, story_ids, pending, .. } =
        import_within(&bytes, package, &previews, designcraft_doc::asset_data::MAX_LINKED_BYTES, true, font_scope)
            .map_err(|e| EngineError::Other(e.to_string()))?;
    d.font_scope = font_scope;
    warnings.extend(import_warnings);
    if !title.is_empty() {
        d.title = title;
    }
    warnings.extend(font_warnings);
    warnings.extend(super::style::grep_style_warnings(&d));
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
    super::native_links::prepare(&mut st, pending);
    let i = s.add_document(st);
    Ok(json!({"index": i, "documentFonts": faces, "warnings": warnings, "warningItems": warning_items}))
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

    /// A new document's IDML with a paragraph style "Arrow" whose bullet is glyph `gid` of
    /// `family` (Regular), as InDesign stores a bullet from a symbol font.
    fn with_glyph_bullet(family: &str, gid: u32) -> std::result::Result<Vec<u8>, Box<dyn std::error::Error>> {
        use std::io::{Read, Write};
        let mut session = Session::new();
        session.execute("file.new", &json!({}))?;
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
            out.start_file(name, zip::write::SimpleFileOptions::default())?;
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
        let (d, _, story_ids) = import_report_with_previews(&idml, None, &std::collections::HashMap::new()).unwrap();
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
        let skipped = import_within(&idml, Some(&package), &Default::default(), (png.len() - 1) as u64, false, 0).unwrap().document;
        let skipped_asset = skipped.assets.values().next().unwrap();
        assert_eq!(skipped_asset.storage, designcraft_doc::Storage::Embedded);
        assert!(skipped_asset.data.is_empty());

        // Within the cap: imported directly into Storage::Linked.
        let linked = import_within(&idml, Some(&package), &Default::default(), png.len() as u64, false, 0).unwrap().document;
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

    #[test]
    fn idml_fonts_xml_postscript_name_resolves_squashed_family() {
        // Register a synthetic font whose PostScript name is TimesNewRomanPSMT-style while
        // the IDML package carries squashed FontFamily="DCTestSquashedTimes" + PostScriptName.
        let ps = "DCTestSquashedTimesPSMT";
        let real_family = "DC Test Real Times";
        let font_bytes = designcraft_fonts::testing::font_with_names(&[(1, real_family), (2, "Regular"), (6, ps)], &['A', 'B']).unwrap();
        designcraft_fonts::FontDb::global().add_font(font_bytes);

        let designmap = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <idPkg:Fonts src="Resources/Fonts.xml"/>
  <idPkg:Styles src="Resources/Styles.xml"/>
  <idPkg:Preferences src="Resources/Preferences.xml"/>
  <idPkg:Story src="Stories/Story_s1.xml"/>
  <idPkg:Spread src="Spreads/Spread_sp1.xml"/>
</Document>"#;
        let fonts_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Fonts xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <FontFamily Self="di1" Name="DCTestSquashedTimes">
    <Font Self="di1Font1" FontFamily="DCTestSquashedTimes" Name="DCTestSquashedTimes" PostScriptName="{ps}" FontStyleName="Regular"/>
  </FontFamily>
</idPkg:Fonts>"#
        );
        let styles_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <RootParagraphStyleGroup Self="u1">
    <ParagraphStyle Self="ParagraphStyle/Body" Name="Body" FontStyle="Regular">
      <Properties><AppliedFont type="string">DCTestSquashedTimes</AppliedFont></Properties>
    </ParagraphStyle>
  </RootParagraphStyleGroup>
  <RootCharacterStyleGroup Self="u2">
    <CharacterStyle Self="CharacterStyle/$ID/[No character style]" Name="$ID/[No character style]"/>
  </RootCharacterStyleGroup>
</idPkg:Styles>"#;
        let prefs_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Preferences xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <DocumentPreference PageWidth="612" PageHeight="792" FacingPages="false"/>
</idPkg:Preferences>"#;
        let story_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" FontStyle="Regular">
        <Properties><AppliedFont type="string">DCTestSquashedTimes</AppliedFont></Properties>
        <Content>Hello</Content>
      </CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#;
        let spread_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <Spread Self="sp1">
    <Page Self="p1" GeometricBounds="0 0 792 612"/>
    <TextFrame Self="tf1" ParentStory="s1" GeometricBounds="72 72 400 400"/>
  </Spread>
</idPkg:Spread>"#;

        let mut buf = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file("mimetype", opts).unwrap();
            std::io::Write::write_all(&mut zip, b"application/vnd.adobe.indesign-idml-package").unwrap();
            for (name, data) in [
                ("designmap.xml", designmap),
                ("Resources/Fonts.xml", fonts_xml.as_str()),
                ("Resources/Styles.xml", styles_xml),
                ("Resources/Preferences.xml", prefs_xml),
                ("Stories/Story_s1.xml", story_xml),
                ("Spreads/Spread_sp1.xml", spread_xml),
            ] {
                zip.start_file(name, opts).unwrap();
                std::io::Write::write_all(&mut zip, data.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        let doc = import_idml_confined(&buf, None, 0).unwrap();
        let body = doc.styles.paragraph.iter().find(|s| s.name == "Body").unwrap();
        assert_eq!(body.chars.font_family.as_deref(), Some(real_family));
        let st = doc.stories.values().next().unwrap();
        assert_eq!(st.chars[0].format.over.font_family.as_deref(), Some(real_family));

        // Also verify import_within resolves Fonts.xml PostScriptName, and that a run with
        // font_family = Some(...) and font_style = None preserves its inherited style.
        let within = import_within(&buf, None, &std::collections::HashMap::new(), designcraft_doc::asset_data::MAX_LINKED_BYTES, false, 0).unwrap();
        assert_eq!(within.document.styles.paragraph.iter().find(|s| s.name == "Body").unwrap().chars.font_family.as_deref(), Some(real_family));

        // Inherited style preservation: Fonts.xml maps ("DCInheritSquashed", "Regular") -> ("DC Inherit Real", "Book"),
        // while a child run has AppliedFont="DCInheritSquashed" without FontStyle (style = None).
        let ps_book = "DCInheritReal-Book";
        designcraft_fonts::FontDb::global().add_font(
            designcraft_fonts::testing::font_with_names(
                &[(1, "DC Inherit Real"), (2, "Regular"), (16, "DC Inherit Real"), (17, "Book"), (6, ps_book)],
                &['A'],
            )
            .unwrap(),
        );
        let fonts_xml2 = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Fonts xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <FontFamily Self="di1" Name="DCInheritSquashed">
    <Font Self="di1Font1" FontFamily="DCInheritSquashed" Name="DCInheritSquashed" PostScriptName="{ps_book}" FontStyleName="Regular"/>
  </FontFamily>
</idPkg:Fonts>"#
        );
        let styles_xml2 = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <RootParagraphStyleGroup Self="u1">
    <ParagraphStyle Self="ParagraphStyle/Body" Name="Body" FontStyle="Bold"/>
  </RootParagraphStyleGroup>
  <RootCharacterStyleGroup Self="u2">
    <CharacterStyle Self="CharacterStyle/$ID/[No character style]" Name="$ID/[No character style]"/>
  </RootCharacterStyleGroup>
</idPkg:Styles>"#;
        let story_xml2 = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Properties><AppliedFont type="string">DCInheritSquashed</AppliedFont></Properties>
        <Content>Hello</Content>
      </CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#;
        let mut buf2 = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf2));
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file("mimetype", opts).unwrap();
            std::io::Write::write_all(&mut zip, b"application/vnd.adobe.indesign-idml-package").unwrap();
            for (name, data) in [
                ("designmap.xml", designmap),
                ("Resources/Fonts.xml", fonts_xml2.as_str()),
                ("Resources/Styles.xml", styles_xml2),
                ("Resources/Preferences.xml", prefs_xml),
                ("Stories/Story_s1.xml", story_xml2),
                ("Spreads/Spread_sp1.xml", spread_xml),
            ] {
                zip.start_file(name, opts).unwrap();
                std::io::Write::write_all(&mut zip, data.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        let doc2 = import_idml_confined(&buf2, None, 0).unwrap();
        let st2 = doc2.stories.values().next().unwrap();
        assert_eq!(st2.chars[0].format.over.font_family.as_deref(), Some("DC Inherit Real"));
        assert_eq!(st2.chars[0].format.over.font_style, None, "inherited style from parent must not be clobbered");
    }

    #[test]
    fn idml_fonts_xml_mixed_family_does_not_overwrite_untouched_styles() {
        // Two pairs under "DC MixedFam": Bold stays "DC MixedFam" / "Bold", while Book resolves
        // to "DC MixedFam Book" / "Regular". "DC MixedFam" + "Italic" (no Fonts.xml entry) must
        // NOT be overwritten to "DC MixedFam Book".
        let ps_bold = "DCMixedFam-Bold";
        let ps_book = "DCMixedFamBook-Regular";
        let db = designcraft_fonts::FontDb::global();
        db.add_font(designcraft_fonts::testing::font_with_names(&[(1, "DC MixedFam"), (2, "Bold"), (6, ps_bold)], &['A']).unwrap());
        db.add_font(designcraft_fonts::testing::font_with_names(&[(1, "DC MixedFam Book"), (2, "Regular"), (6, ps_book)], &['B']).unwrap());

        let designmap = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <idPkg:Fonts src="Resources/Fonts.xml"/>
  <idPkg:Styles src="Resources/Styles.xml"/>
  <idPkg:Preferences src="Resources/Preferences.xml"/>
  <idPkg:Story src="Stories/Story_s1.xml"/>
  <idPkg:Spread src="Spreads/Spread_sp1.xml"/>
</Document>"#;
        let fonts_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Fonts xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <FontFamily Self="di1" Name="DC MixedFam">
    <Font Self="di1Font1" FontFamily="DC MixedFam" Name="DC MixedFam Bold" PostScriptName="{ps_bold}" FontStyleName="Bold"/>
    <Font Self="di1Font2" FontFamily="DC MixedFam" Name="DC MixedFam Book" PostScriptName="{ps_book}" FontStyleName="Book"/>
  </FontFamily>
</idPkg:Fonts>"#
        );
        let styles_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <RootParagraphStyleGroup Self="u1">
    <ParagraphStyle Self="ParagraphStyle/Book" Name="Book" FontStyle="Book">
      <Properties><AppliedFont type="string">DC MixedFam</AppliedFont></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Bold" Name="Bold" FontStyle="Bold">
      <Properties><AppliedFont type="string">DC MixedFam</AppliedFont></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Italic" Name="Italic" FontStyle="Italic">
      <Properties><AppliedFont type="string">DC MixedFam</AppliedFont></Properties>
    </ParagraphStyle>
  </RootParagraphStyleGroup>
  <RootCharacterStyleGroup Self="u2">
    <CharacterStyle Self="CharacterStyle/$ID/[No character style]" Name="$ID/[No character style]"/>
  </RootCharacterStyleGroup>
</idPkg:Styles>"#;
        let prefs_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Preferences xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <DocumentPreference PageWidth="612" PageHeight="792" FacingPages="false"/>
</idPkg:Preferences>"#;
        let story_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Book">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Hi </Content></CharacterStyleRange>
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" FontStyle="Bold"><Content>there</Content></CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#;
        let spread_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
  <Spread Self="sp1"><Page Self="p1" GeometricBounds="0 0 792 612"/><TextFrame Self="tf1" ParentStory="s1" GeometricBounds="72 72 400 400"/></Spread>
</idPkg:Spread>"#;

        let mut buf = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file("mimetype", opts).unwrap();
            std::io::Write::write_all(&mut zip, b"application/vnd.adobe.indesign-idml-package").unwrap();
            for (name, data) in [
                ("designmap.xml", designmap),
                ("Resources/Fonts.xml", fonts_xml.as_str()),
                ("Resources/Styles.xml", styles_xml),
                ("Resources/Preferences.xml", prefs_xml),
                ("Stories/Story_s1.xml", story_xml),
                ("Spreads/Spread_sp1.xml", spread_xml),
            ] {
                zip.start_file(name, opts).unwrap();
                std::io::Write::write_all(&mut zip, data.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        let doc = import_idml_confined(&buf, None, 0).unwrap();
        let book = doc.styles.paragraph.iter().find(|s| s.name == "Book").unwrap();
        assert_eq!((book.chars.font_family.as_deref(), book.chars.font_style.as_deref()), (Some("DC MixedFam Book"), Some("Regular")));
        let bold = doc.styles.paragraph.iter().find(|s| s.name == "Bold").unwrap();
        assert_eq!((bold.chars.font_family.as_deref(), bold.chars.font_style.as_deref()), (Some("DC MixedFam"), Some("Bold")));
        let italic = doc.styles.paragraph.iter().find(|s| s.name == "Italic").unwrap();
        assert_eq!((italic.chars.font_family.as_deref(), italic.chars.font_style.as_deref()), (Some("DC MixedFam"), Some("Italic")));
        // Child run inheriting DC MixedFam from Book and overriding only FontStyle="Bold" must
        // keep DC MixedFam (not inherit the rewritten "DC MixedFam Book").
        let st = doc.stories.values().next().unwrap();
        assert_eq!(st.chars[1].format.over.font_family.as_deref(), Some("DC MixedFam"));
        assert_eq!(st.chars[1].format.over.font_style.as_deref(), Some("Bold"));
    }

    type Pair = (String, String);

    fn pair(family: &str, style: &str) -> Pair {
        (family.to_string(), style.to_string())
    }

    fn para_style(name: &str, based_on: Option<&str>, family: Option<&str>, style: Option<&str>) -> designcraft_doc::ParagraphStyle {
        let chars =
            designcraft_doc::CharAttrs { font_family: family.map(str::to_string), font_style: style.map(str::to_string), ..Default::default() };
        designcraft_doc::ParagraphStyle {
            name: name.into(),
            based_on: based_on.map(str::to_string),
            next_style: None,
            para: Default::default(),
            chars,
            shortcut: String::new(),
        }
    }

    fn char_style(name: &str, family: Option<&str>, style: Option<&str>) -> designcraft_doc::CharacterStyle {
        let chars =
            designcraft_doc::CharAttrs { font_family: family.map(str::to_string), font_style: style.map(str::to_string), ..Default::default() };
        designcraft_doc::CharacterStyle { name: name.into(), based_on: None, chars, shortcut: String::new() }
    }

    /// A run of `len` bytes in character style `style` (none when empty), with a font style of its own.
    fn run(len: usize, style: &str, font_style: Option<&str>) -> designcraft_doc::CharRun {
        let mut format = designcraft_doc::CharFormat::default();
        if !style.is_empty() {
            format.style = style.into();
        }
        format.over.font_style = font_style.map(str::to_string);
        designcraft_doc::CharRun { len, format }
    }

    /// A document with these styles and one story: `text`, each paragraph in the style `paras` names.
    fn font_doc(
        para_styles: Vec<designcraft_doc::ParagraphStyle>,
        char_styles: Vec<designcraft_doc::CharacterStyle>,
        text: &str,
        paras: &[&str],
        runs: Vec<designcraft_doc::CharRun>,
    ) -> Document {
        let mut doc = Document::new(&designcraft_doc::build::NewDocument::default());
        let styles = Arc::make_mut(&mut doc.styles);
        styles.paragraph.extend(para_styles);
        styles.character.extend(char_styles);
        let mut story = Story::with_text(StoryId(doc.alloc()), text, Default::default());
        story.paras = paras.iter().map(|style| designcraft_doc::ParaFormat { style: (*style).into(), ..Default::default() }).collect();
        assert_eq!((story.paras.len(), runs.iter().map(|r| r.len).sum::<usize>()), (story.para_ranges().len(), text.len()));
        story.chars = runs;
        doc.stories = Default::default();
        doc.stories.insert(story.id, Arc::new(story));
        doc
    }

    /// The font each byte of the document's story is drawn in, as the renderer resolves it: the
    /// paragraph's style, the run's character style, then the run's own values. A paragraph's
    /// return is part of the paragraph it ends.
    fn drawn_fonts(doc: &Document) -> Vec<Pair> {
        let st = doc.stories.values().next().unwrap();
        let starts: Vec<usize> = st.para_ranges().iter().map(|r| r.start).collect();
        let mut out = Vec::new();
        for r in &st.chars {
            for _ in 0..r.len {
                let pi = starts.iter().rposition(|start| *start <= out.len()).unwrap();
                let base = doc.styles.resolve_para(&st.paras[pi]).1;
                let drawn = doc.styles.resolve_char(&base, &r.format);
                out.push((drawn.font_family, drawn.font_style));
            }
        }
        assert_eq!(out.len(), st.text.len(), "the runs cover the text");
        out
    }

    /// Fonts.xml entries: (family, style, PostScript name).
    fn fonts_xml(entries: &[(&str, &str, &str)]) -> std::collections::HashMap<(String, String), String> {
        entries.iter().map(|(family, style, ps)| (pair(family, style), (*ps).to_string())).collect()
    }

    fn add_font(names: &[(u16, &str)]) {
        designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with_names(names, &['A']).unwrap());
    }

    #[test]
    fn idml_font_pairs_resolve_per_paragraph_and_through_character_styles() {
        // "DC Span Fam" Book is the Regular of another family; its Bold stays where it is.
        add_font(&[(1, "DC Span Fam"), (2, "Bold"), (6, "DCSpanFam-Bold")]);
        add_font(&[(1, "DC Span Fam Book"), (2, "Regular"), (6, "DCSpanFamBook-Regular")]);
        let fonts = fonts_xml(&[("DC Span Fam", "Bold", "DCSpanFam-Bold"), ("DC Span Fam", "Book", "DCSpanFamBook-Regular")]);
        let mut doc = font_doc(
            vec![para_style("Book", None, Some("DC Span Fam"), Some("Book")), para_style("Other", None, Some("DC Span Other"), Some("Regular"))],
            vec![char_style("Strong", None, Some("Bold"))],
            "ab\ncd\nef\ngh\nij",
            &["Book", "Other", "Book", "Other", "Book"],
            vec![
                run(1, "", None),
                // Bold from inside a Book paragraph into an Other one.
                run(4, "", Some("Bold")),
                run(3, "", None),
                // Bold from the return that ends a Book paragraph into an Other one.
                run(3, "", Some("Bold")),
                run(1, "", None),
                // A character style that sets only Bold, in a Book paragraph.
                run(2, "Strong", None),
            ],
        );
        let before = drawn_fonts(&doc);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);
        let expected: Vec<Pair> =
            before.iter().map(|p| if *p == pair("DC Span Fam", "Book") { pair("DC Span Fam Book", "Regular") } else { p.clone() }).collect();
        assert!(expected.contains(&pair("DC Span Fam", "Bold")) && expected.contains(&pair("DC Span Other", "Bold")));
        assert_eq!(drawn_fonts(&doc), expected, "only Book text moves to the other family");
    }

    #[test]
    fn idml_implicit_regular_takes_the_style_its_postscript_name_resolves_to() {
        // The package's "DC Impl Alias" Regular is the Book of "DC Impl Real".
        add_font(&[(1, "DC Impl Real"), (2, "Regular"), (16, "DC Impl Real"), (17, "Book"), (6, "DCImplReal-Book")]);
        let fonts = fonts_xml(&[("DC Impl Alias", "Regular", "DCImplReal-Book")]);
        let mut doc = font_doc(
            vec![
                // No style named: Regular, by default.
                para_style("Implicit", None, Some("DC Impl Alias"), None),
                para_style("Child", Some("Implicit"), None, None),
                para_style("Heavy", None, Some("DC Impl Else"), Some("Bold")),
            ],
            // A family alone: the style is that of the paragraph it is used in.
            vec![char_style("Face", Some("DC Impl Alias"), None)],
            "ab\ncd\nef\ngh",
            &["Implicit", "Child", "Heavy", "Implicit"],
            vec![run(6, "", None), run(2, "Face", None), run(1, "", None), run(2, "Face", None)],
        );
        let before = drawn_fonts(&doc);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);
        let expected: Vec<Pair> = before
            .iter()
            .map(|(family, style)| match (family.as_str(), style.as_str()) {
                ("DC Impl Alias", "Regular") => pair("DC Impl Real", "Book"),
                ("DC Impl Alias", style) => pair("DC Impl Real", style),
                _ => pair(family, style),
            })
            .collect();
        assert!(expected.contains(&pair("DC Impl Real", "Book")) && expected.contains(&pair("DC Impl Real", "Bold")));
        assert_eq!(drawn_fonts(&doc), expected);
        let child = doc.styles.paragraph.iter().find(|s| s.name == "Child").unwrap();
        assert_eq!((&child.chars.font_family, &child.chars.font_style), (&None, &None), "what Based On gives is not repeated");
    }

    #[test]
    fn idml_ruby_and_kenten_fonts_resolve_an_unnamed_style_as_regular() {
        add_font(&[(1, "DC Aux Real"), (2, "Regular"), (16, "DC Aux Real"), (17, "Book"), (6, "DCAuxReal-Book")]);
        let fonts = fonts_xml(&[("DC Aux Alias", "Regular", "DCAuxReal-Book")]);
        let mut marks = para_style("Marks", None, None, None);
        let unnamed = || (Some("DC Aux Alias".to_string()), Some(String::new()));
        (marks.chars.kenten_font, marks.chars.kenten_font_style) = unnamed();
        (marks.chars.ruby_font, marks.chars.ruby_font_style) = unnamed();
        (marks.para.bullet_font, marks.para.bullet_font_style) = unnamed();
        let mut doc = font_doc(vec![marks], vec![], "a", &["Marks"], vec![run(1, "", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);
        let (para, chars) = doc.styles.resolve_para_style("Marks");
        // Ruby and kenten draw an unnamed style as Regular, which is the real family's Book.
        assert_eq!((chars.kenten_font, chars.kenten_font_style), pair("DC Aux Real", "Book"));
        assert_eq!((chars.ruby_font, chars.ruby_font_style), pair("DC Aux Real", "Book"));
        // A bullet with no style named is drawn in the paragraph's: only its family is resolved.
        assert_eq!((para.bullet_font, para.bullet_font_style), pair("DC Aux Real", ""));
    }

    #[test]
    fn idml_font_pairs_are_read_as_far_up_a_based_on_chain_as_the_renderer_reads() {
        add_font(&[(1, "DC Deep Real"), (2, "Regular"), (6, "DCDeepReal-Regular")]);
        let fonts = fonts_xml(&[("DC Deep Alias", "Bold", "DCDeepReal-Regular")]);
        // The family is set at the root only, and every style below it sets Bold itself.
        let names: Vec<String> = (0..40).map(|i| format!("Deep{i}")).collect();
        let mut styles = vec![para_style(&names[0], None, Some("DC Deep Alias"), None)];
        styles.extend((1..names.len()).map(|i| para_style(&names[i], Some(&names[i - 1]), None, Some("Bold"))));
        let text = vec!["x"; names.len()].join("\n");
        let paras: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut doc = font_doc(styles, vec![], &text, &paras, vec![run(text.len(), "", None)]);
        let before = drawn_fonts(&doc);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);
        // A style too deep for the root's family to reach its text is not in that family, so
        // its Bold is not that family's Bold either.
        let reached = |p: &Pair| p.0 == "DC Deep Alias";
        assert!(before.iter().any(reached) && !before.iter().all(reached));
        let expected: Vec<Pair> = before.iter().map(|p| if reached(p) { pair("DC Deep Real", "Regular") } else { p.clone() }).collect();
        assert_eq!(drawn_fonts(&doc), expected);
    }

    #[test]
    fn idml_ruby_and_kenten_fonts_preserve_mapped_style_when_inherited_is_none() {
        add_font(&[(1, "DC Aux2 Real"), (2, "Regular"), (16, "DC Aux2 Real"), (17, "Book"), (6, "DCAux2Real-Book")]);
        add_font(&[(1, "DC Aux2 Real"), (2, "Regular"), (6, "DCAux2Real-Regular")]);
        let fonts = fonts_xml(&[("DC Aux2 Alias", "Regular", "DCAux2Real-Book")]);
        let mut parent = para_style("AuxParent", None, None, None);
        parent.chars.kenten_font = Some("DC Aux2 Alias".into());
        parent.chars.ruby_font = Some("DC Aux2 Alias".into());
        let mut child = para_style("AuxChild", Some("AuxParent"), None, None);
        child.chars.kenten_font = Some("DC Aux2 Alias".into());
        child.chars.ruby_font = Some("DC Aux2 Alias".into());
        let mut doc = font_doc(vec![parent, child], vec![], "a\nb", &["AuxParent", "AuxChild"], vec![run(3, "", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        let parent_style = doc.styles.paragraph.iter().find(|s| s.name == "AuxParent").unwrap();
        assert_eq!(
            (parent_style.chars.kenten_font.as_deref(), parent_style.chars.kenten_font_style.as_deref()),
            (Some("DC Aux2 Real"), Some("Book"))
        );
        assert_eq!((parent_style.chars.ruby_font.as_deref(), parent_style.chars.ruby_font_style.as_deref()), (Some("DC Aux2 Real"), Some("Book")));

        let child_style = doc.styles.paragraph.iter().find(|s| s.name == "AuxChild").unwrap();
        assert_eq!(
            (child_style.chars.kenten_font.as_deref(), child_style.chars.kenten_font_style.as_deref()),
            (Some("DC Aux2 Real"), None),
            "child genuinely inherits Book from AuxParent"
        );
        assert_eq!(
            (child_style.chars.ruby_font.as_deref(), child_style.chars.ruby_font_style.as_deref()),
            (Some("DC Aux2 Real"), None),
            "child genuinely inherits Book from AuxParent"
        );

        for name in ["AuxParent", "AuxChild"] {
            let (_, chars) = doc.styles.resolve_para_style(name);
            assert_eq!((chars.kenten_font, chars.kenten_font_style), pair("DC Aux2 Real", "Book"), "{name}");
            assert_eq!((chars.ruby_font, chars.ruby_font_style), pair("DC Aux2 Real", "Book"), "{name}");
        }
    }

    #[test]
    fn idml_automatic_character_styles_preserve_remapped_paragraph_family() {
        let chars_needed = &['A', 'b', 'c', 'x', ' '];
        designcraft_fonts::FontDb::global()
            .add_font(designcraft_fonts::testing::font_with_names(&[(1, "DC Auto Fam"), (2, "Bold"), (6, "DCAutoFam-Bold")], chars_needed).unwrap());
        designcraft_fonts::FontDb::global().add_font(
            designcraft_fonts::testing::font_with_names(&[(1, "DC Auto Fam Book"), (2, "Regular"), (6, "DCAutoFamBook-Regular")], chars_needed)
                .unwrap(),
        );
        let fonts = fonts_xml(&[("DC Auto Fam", "Book", "DCAutoFamBook-Regular"), ("DC Auto Fam", "Bold", "DCAutoFam-Bold")]);

        let mut s = Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        let text = "A bb xx cc";
        let r = s.execute("frame.create", &serde_json::json!({"rect": [72, 72, 400, 200], "content": "text", "text": text})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());

        let mut lead = para_style("Lead", None, Some("DC Auto Fam"), Some("Book"));
        lead.para.drop_cap_lines = Some(2);
        lead.para.drop_cap_chars = Some(1);
        lead.para.drop_cap_style = Some("AutoBold".into());
        lead.para.nested_styles = Some(vec![
            designcraft_doc::NestedStyle { style: "AutoBold".into(), until: designcraft_doc::NestedUntil::Dropcap, through: true, count: 1 },
            designcraft_doc::NestedStyle { style: "AutoBold".into(), until: designcraft_doc::NestedUntil::Words, through: true, count: 1 },
        ]);
        lead.para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "AutoBold".into(), pattern: "cc".into() }]);

        let mut doc = (*s.doc().unwrap().doc).clone();
        let styles = Arc::make_mut(&mut doc.styles);
        styles.paragraph.push(lead);
        styles.character.push(char_style("AutoBold", None, Some("Bold")));
        Arc::make_mut(doc.stories.get_mut(&sid).unwrap()).paras[0].style = "Lead".into();

        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        let cs = designcraft_compose::compose_story(&doc, sid, &Default::default());
        let face_at = |byte: usize| -> Pair {
            let g = cs.frames[0].lines.iter().flat_map(|l| &l.glyphs).find(|g| g.byte == byte).unwrap();
            (g.face.family.clone(), g.face.style.clone())
        };
        assert_eq!(face_at(0), pair("DC Auto Fam", "Bold"), "drop cap");
        assert_eq!(face_at(text.find("bb").unwrap()), pair("DC Auto Fam", "Bold"), "nested style");
        assert_eq!(face_at(text.find("xx").unwrap()), pair("DC Auto Fam Book", "Regular"), "plain paragraph text");
        assert_eq!(face_at(text.find("cc").unwrap()), pair("DC Auto Fam", "Bold"), "GREP style");
    }

    #[test]
    fn idml_ruby_and_kenten_style_only_override_maps_under_inherited_family() {
        add_font(&[(1, "DC AuxStyle Book Real"), (2, "Regular"), (6, "DCAuxStyleBookReal-Regular")]);
        add_font(&[(1, "DC AuxStyle Bold Real"), (2, "Bold"), (6, "DCAuxStyleBoldReal-Bold")]);
        let fonts =
            fonts_xml(&[("DC AuxStyle Alias", "Book", "DCAuxStyleBookReal-Regular"), ("DC AuxStyle Alias", "Bold", "DCAuxStyleBoldReal-Bold")]);
        let mut parent = para_style("AuxStyleParent", None, None, None);
        parent.chars.kenten_font = Some("DC AuxStyle Alias".into());
        parent.chars.kenten_font_style = Some("Book".into());
        parent.chars.ruby_font = Some("DC AuxStyle Alias".into());
        parent.chars.ruby_font_style = Some("Book".into());
        let mut child = para_style("AuxStyleChild", Some("AuxStyleParent"), None, None);
        child.chars.kenten_font_style = Some("Bold".into());
        child.chars.ruby_font_style = Some("Bold".into());
        let mut doc = font_doc(vec![parent, child], vec![], "a\nb", &["AuxStyleParent", "AuxStyleChild"], vec![run(3, "", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        let child_style = doc.styles.paragraph.iter().find(|s| s.name == "AuxStyleChild").unwrap();
        assert_eq!(
            (child_style.chars.kenten_font.as_deref(), child_style.chars.kenten_font_style.as_deref()),
            (Some("DC AuxStyle Bold Real"), Some("Bold"))
        );
        assert_eq!(
            (child_style.chars.ruby_font.as_deref(), child_style.chars.ruby_font_style.as_deref()),
            (Some("DC AuxStyle Bold Real"), Some("Bold"))
        );
        let (_, chars) = doc.styles.resolve_para_style("AuxStyleChild");
        assert_eq!((chars.kenten_font, chars.kenten_font_style), pair("DC AuxStyle Bold Real", "Bold"));
        assert_eq!((chars.ruby_font, chars.ruby_font_style), pair("DC AuxStyle Bold Real", "Bold"));
    }

    #[test]
    fn idml_auxiliary_character_style_without_style_preserves_paragraph_bold() {
        add_font(&[(1, "DC AuxChar Real"), (2, "Regular"), (16, "DC AuxChar Real"), (17, "Book"), (6, "DCAuxCharReal-Book")]);
        add_font(&[(1, "DC AuxChar Real"), (2, "Bold"), (6, "DCAuxCharReal-Bold")]);
        let fonts = fonts_xml(&[("DC AuxChar Alias", "Regular", "DCAuxCharReal-Book"), ("DC AuxChar Alias", "Bold", "DCAuxCharReal-Bold")]);
        let mut bold_para = para_style("BoldMarks", None, None, None);
        bold_para.chars.kenten_font_style = Some("Bold".into());
        bold_para.chars.ruby_font_style = Some("Bold".into());
        let default_para = para_style("DefaultMarks", None, None, None);
        let mut aux_char = char_style("AuxMark", None, None);
        aux_char.chars.kenten_font = Some("DC AuxChar Alias".into());
        aux_char.chars.ruby_font = Some("DC AuxChar Alias".into());
        let mut doc = font_doc(
            vec![bold_para, default_para],
            vec![aux_char],
            "a\nb",
            &["BoldMarks", "DefaultMarks"],
            vec![run(2, "AuxMark", None), run(1, "AuxMark", None)],
        );
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        let cs = doc.styles.character.iter().find(|s| s.name == "AuxMark").unwrap();
        assert_eq!(
            (cs.chars.kenten_font.as_deref(), cs.chars.kenten_font_style.as_deref()),
            (Some("DC AuxChar Real"), None),
            "character style without auxiliary style must not default to Regular/Book before paragraph cascade"
        );
        assert_eq!((cs.chars.ruby_font.as_deref(), cs.chars.ruby_font_style.as_deref()), (Some("DC AuxChar Real"), None));

        let st = doc.stories.values().next().unwrap();
        let bold_base = doc.styles.resolve_para(&st.paras[0]).1;
        let bold_resolved = doc.styles.resolve_char(&bold_base, &st.chars[0].format);
        assert_eq!((bold_resolved.kenten_font, bold_resolved.kenten_font_style), pair("DC AuxChar Real", "Bold"));
        assert_eq!((bold_resolved.ruby_font, bold_resolved.ruby_font_style), pair("DC AuxChar Real", "Bold"));

        let def_base = doc.styles.resolve_para(&st.paras[1]).1;
        let def_resolved = doc.styles.resolve_char(&def_base, &st.chars[1].format);
        assert_eq!((def_resolved.kenten_font, def_resolved.kenten_font_style), pair("DC AuxChar Real", "Book"));
        assert_eq!((def_resolved.ruby_font, def_resolved.ruby_font_style), pair("DC AuxChar Real", "Book"));
    }

    #[test]
    fn idml_auxiliary_child_reads_actual_rewritten_parent_style() {
        add_font(&[(1, "DC AuxTopo Real"), (2, "Regular"), (16, "DC AuxTopo Real"), (17, "Book"), (6, "DCAuxTopoReal-Book")]);
        let fonts = fonts_xml(&[("DC AuxTopo Alias", "Regular", "DCAuxTopoReal-Book")]);

        // Child appears before Parent so topological ordering must resolve Parent first.
        let mut child = char_style("TopoChild", None, None);
        child.based_on = Some("TopoParent".into());
        child.chars.kenten_font = Some("DC AuxTopo Alias".into());
        child.chars.ruby_font = Some("DC AuxTopo Alias".into());
        let mut parent = char_style("TopoParent", None, None);
        parent.chars.kenten_font = Some("DC AuxTopo Alias".into());
        parent.chars.kenten_font_style = Some("Regular".into());
        parent.chars.ruby_font = Some("DC AuxTopo Alias".into());
        parent.chars.ruby_font_style = Some("Regular".into());

        // Also verify cyclic Based On chains terminate safely.
        let mut cyc_a = char_style("CycleA", None, None);
        cyc_a.based_on = Some("CycleB".into());
        let mut cyc_b = char_style("CycleB", None, None);
        cyc_b.based_on = Some("CycleA".into());

        let mut doc = font_doc(vec![], vec![child, parent, cyc_a, cyc_b], "a", &[""], vec![run(1, "TopoChild", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        let parent_cs = doc.styles.character.iter().find(|s| s.name == "TopoParent").unwrap();
        assert_eq!((parent_cs.chars.kenten_font.as_deref(), parent_cs.chars.kenten_font_style.as_deref()), (Some("DC AuxTopo Real"), Some("Book")));
        let child_cs = doc.styles.character.iter().find(|s| s.name == "TopoChild").unwrap();
        assert_eq!(
            (child_cs.chars.kenten_font.as_deref(), child_cs.chars.kenten_font_style.as_deref()),
            (Some("DC AuxTopo Real"), None),
            "child reads parent's actual rewritten Book style and keeps None"
        );
        assert_eq!((child_cs.chars.ruby_font.as_deref(), child_cs.chars.ruby_font_style.as_deref()), (Some("DC AuxTopo Real"), None));
    }

    #[test]
    fn idml_removing_grep_rule_restores_remapped_paragraph_family() {
        let chars_needed = &['c', 'x', ' '];
        designcraft_fonts::FontDb::global()
            .add_font(designcraft_fonts::testing::font_with_names(&[(1, "DC Grep Fam"), (2, "Bold"), (6, "DCGrepFam-Bold")], chars_needed).unwrap());
        designcraft_fonts::FontDb::global().add_font(
            designcraft_fonts::testing::font_with_names(&[(1, "DC Grep Fam Book"), (2, "Regular"), (6, "DCGrepFamBook-Regular")], chars_needed)
                .unwrap(),
        );
        let fonts = fonts_xml(&[("DC Grep Fam", "Book", "DCGrepFamBook-Regular"), ("DC Grep Fam", "Bold", "DCGrepFam-Bold")]);

        let mut s = Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        let text = "xx cc";
        let r = s.execute("frame.create", &serde_json::json!({"rect": [72, 72, 400, 200], "content": "text", "text": text})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());

        let mut lead = para_style("LeadGrep", None, Some("DC Grep Fam"), Some("Book"));
        lead.para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "AutoBold".into(), pattern: "cc".into() }]);

        let mut doc = (*s.doc().unwrap().doc).clone();
        let styles = Arc::make_mut(&mut doc.styles);
        styles.paragraph.push(lead);
        styles.character.push(char_style("AutoBold", None, Some("Bold")));
        Arc::make_mut(doc.stories.get_mut(&sid).unwrap()).paras[0].style = "LeadGrep".into();

        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        let face_at = |d: &Document, byte: usize| -> Pair {
            let cs = designcraft_compose::compose_story(d, sid, &Default::default());
            let g = cs.frames[0].lines.iter().flat_map(|l| &l.glyphs).find(|g| g.byte == byte).unwrap();
            (g.face.family.clone(), g.face.style.clone())
        };
        assert_eq!(face_at(&doc, 0), pair("DC Grep Fam Book", "Regular"));
        assert_eq!(face_at(&doc, 3), pair("DC Grep Fam", "Bold"));
        assert!(
            doc.stories[&sid].chars.iter().all(|r| r.format.over.font_family.is_none()),
            "automatic rule compensation must not leave untracked local run overrides"
        );

        let styles = Arc::make_mut(&mut doc.styles);
        styles.paragraph.iter_mut().find(|p| p.name == "LeadGrep").unwrap().para.grep_styles = None;
        assert_eq!(face_at(&doc, 3), pair("DC Grep Fam Book", "Regular"), "removing GREP rule restores remapped paragraph font");
    }

    #[test]
    fn idml_automatic_rule_normalizes_empty_aux_style_to_regular() {
        add_font(&[(1, "DC AuxEmpty Real"), (2, "Regular"), (6, "DCAuxEmptyReal-Regular")]);
        let fonts = fonts_xml(&[("DC AuxEmpty Alias", "Regular", "DCAuxEmptyReal-Regular")]);

        let mut lead = para_style("AuxEmptyPara", None, None, None);
        lead.chars.kenten_font = Some("DC AuxEmpty Alias".into());
        lead.chars.kenten_font_style = Some("Regular".into());
        lead.chars.ruby_font = Some("DC AuxEmpty Alias".into());
        lead.chars.ruby_font_style = Some("Regular".into());
        lead.para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "AuxEmptyMark".into(), pattern: "cc".into() }]);

        let mut mark = char_style("AuxEmptyMark", None, None);
        mark.chars.kenten_font_style = Some(String::new());
        mark.chars.ruby_font_style = Some("   ".into());

        let mut doc = font_doc(vec![lead], vec![mark], "xx cc", &["AuxEmptyPara"], vec![run(5, "", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        let ps = doc.styles.paragraph.iter().find(|p| p.name == "AuxEmptyPara").unwrap();
        assert_eq!(
            ps.para.grep_styles.as_ref().unwrap()[0].style,
            "AuxEmptyMark",
            "empty or whitespace-only kenten/ruby style must normalize to Regular and match without spurious compensation"
        );
    }

    #[test]
    fn idml_automatic_rule_compensation_preserves_32_style_chain_budget() {
        let chars_needed = &['c', 'x', ' '];
        designcraft_fonts::FontDb::global().add_font(
            designcraft_fonts::testing::font_with_names(&[(1, "DC Chain Fam"), (2, "Bold"), (6, "DCChainFam-Bold")], chars_needed).unwrap(),
        );
        designcraft_fonts::FontDb::global().add_font(
            designcraft_fonts::testing::font_with_names(&[(1, "DC Chain Fam Book"), (2, "Regular"), (6, "DCChainFamBook-Regular")], chars_needed)
                .unwrap(),
        );
        let fonts = fonts_xml(&[("DC Chain Fam", "Book", "DCChainFamBook-Regular"), ("DC Chain Fam", "Bold", "DCChainFam-Bold")]);

        let mut s = Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        let r = s.execute("frame.create", &serde_json::json!({"rect": [72, 72, 400, 200], "content": "text", "text": "xx cc"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());

        let mut lead = para_style("ChainLead", None, Some("DC Chain Fam"), Some("Book"));
        lead.para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "Chain31".into(), pattern: "cc".into() }]);

        let mut doc = (*s.doc().unwrap().doc).clone();
        let styles = Arc::make_mut(&mut doc.styles);
        styles.paragraph.push(lead);

        let mut root = char_style("Chain0", None, None);
        root.chars.tracking = Some(25.0);
        styles.character.push(root);
        for i in 1..31 {
            let mut cs = char_style(&format!("Chain{i}"), None, None);
            cs.based_on = Some(format!("Chain{}", i - 1));
            styles.character.push(cs);
        }
        let mut tip = char_style("Chain31", None, Some("Bold"));
        tip.based_on = Some("Chain30".into());
        styles.character.push(tip);

        Arc::make_mut(doc.stories.get_mut(&sid).unwrap()).paras[0].style = "ChainLead".into();

        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        let lead_after = doc.styles.resolve_para_style("ChainLead").0;
        let comp_name = &lead_after.grep_styles[0].style;
        assert_ne!(comp_name, "Chain31", "compensation style should be generated for remapped paragraph family");

        let comp_cs = doc.styles.character.iter().find(|c| &c.name == comp_name).unwrap();
        assert_eq!(comp_cs.based_on.as_deref(), Some("Chain31"), "compensation must follow its source style");
        assert_eq!(doc.styles.char_style_attrs(comp_name).tracking, Some(25.0), "oldest ancestor tracking must remain effective");
        let mut edited = doc.clone();
        Arc::make_mut(&mut edited.styles).character.iter_mut().find(|c| c.name == "Chain31").unwrap().chars.size = Some(17.0);
        assert_eq!(edited.styles.char_style_attrs(comp_name).size, Some(17.0), "a later edit of the source style must reach the rule");

        // The extra step goes where the style goes: a rename, and a copy into another document.
        let mut s = Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        let mut adopted = (*s.doc().unwrap().doc).clone();
        let mut story = designcraft_doc::Story::with_text(designcraft_doc::StoryId(99), "abc", Default::default());
        story.paras[0].style = "ChainLead".into();
        adopted.adopt_text_styles_and_swatches(&doc, &mut story).unwrap();
        assert_eq!(adopted.styles.char_style_attrs(comp_name).tracking, Some(25.0));
        s.edit(|d, _| {
            d.styles = doc.styles.clone();
            Ok(())
        })
        .unwrap();
        s.execute("style.character.edit", &serde_json::json!({"name": comp_name, "rename": "Renamed"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.styles.char_style_attrs("Renamed").tracking, Some(25.0));

        let cs = designcraft_compose::compose_story(&doc, sid, &Default::default());
        let g = cs.frames[0].lines.iter().flat_map(|l| &l.glyphs).find(|g| g.byte == 3).unwrap();
        assert_eq!((g.face.family.clone(), g.face.style.clone()), pair("DC Chain Fam", "Bold"));
    }

    #[test]
    fn idml_fonts_xml_unresolved_sibling_does_not_rewrite_other_styles() {
        add_font(&[(1, "DC UnresFam Narrow"), (2, "Regular"), (6, "DCUnresFamNarrow-Regular")]);
        let fonts = fonts_xml(&[("DC UnresFam", "Narrow", "DCUnresFamNarrow-Regular"), ("DC UnresFam", "Italic", "DCUnresFam-Italic-Missing")]);
        let narrow = para_style("NarrowPara", None, Some("DC UnresFam"), Some("Narrow"));
        let italic = para_style("ItalicPara", None, Some("DC UnresFam"), Some("Italic"));
        let mut doc = font_doc(vec![narrow, italic], vec![], "a", &["ItalicPara"], vec![run(1, "", None)]);

        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        let narrow_after = doc.styles.paragraph.iter().find(|p| p.name == "NarrowPara").unwrap();
        assert_eq!(
            (narrow_after.chars.font_family.as_deref(), narrow_after.chars.font_style.as_deref()),
            (Some("DC UnresFam Narrow"), Some("Regular")),
        );
        let italic_after = doc.styles.paragraph.iter().find(|p| p.name == "ItalicPara").unwrap();
        assert_eq!(
            (italic_after.chars.font_family.as_deref(), italic_after.chars.font_style.as_deref()),
            (Some("DC UnresFam"), Some("Italic")),
            "unresolved sibling must prevent family-only fallback from rewriting ItalicPara"
        );
    }

    #[test]
    fn topo_style_order_handles_long_chain_without_stack_overflow() {
        let names: Vec<String> = (0..50_000).map(|i| format!("S{i}")).collect();
        let entries: Vec<(&str, Option<&str>)> = (0..50_000).map(|i| (names[i].as_str(), i.checked_sub(1).map(|p| names[p].as_str()))).collect();
        let (_, order) = topo_style_order(entries.into_iter().rev());
        assert_eq!(order.len(), 50_000);
        // Reversed input puts S49999 at index 0 and S0 at index 49999; parent-before-child emits S0 first.
        assert_eq!(order[0], 49_999);
        assert_eq!(order[49_999], 0);
    }

    #[test]
    fn idml_bullet_number_and_line_styles_preserve_remapped_paragraph_family() {
        add_font(&[(1, "DC RuleFam"), (2, "Bold"), (6, "DCRuleFam-Bold")]);
        add_font(&[(1, "DC RuleFam Book"), (2, "Regular"), (6, "DCRuleFamBook-Regular")]);
        let fonts = fonts_xml(&[("DC RuleFam", "Book", "DCRuleFamBook-Regular"), ("DC RuleFam", "Bold", "DCRuleFam-Bold")]);

        let mut para = para_style("RulePara", None, Some("DC RuleFam"), Some("Book"));
        para.para.nested_line_styles = Some(vec![designcraft_doc::NestedLineStyle { style: "RuleBold".into(), lines: 1 }]);
        para.para.bullet_char_style = Some("RuleBold".into());
        para.para.number_char_style = Some("RuleBold".into());
        let bold = char_style("RuleBold", None, Some("Bold"));

        let mut doc = font_doc(vec![para], vec![bold], "abc", &["RulePara"], vec![run(3, "", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        let para_after = doc.styles.resolve_para_style("RulePara").0;
        for (label, name) in [
            ("nested_line_styles", para_after.nested_line_styles[0].style.as_str()),
            ("bullet_char_style", para_after.bullet_char_style.as_str()),
            ("number_char_style", para_after.number_char_style.as_str()),
        ] {
            assert_ne!(name, "RuleBold", "{label} must be compensated");
            let attrs = doc.styles.char_style_attrs(name);
            assert_eq!(
                (attrs.font_family.as_deref(), attrs.font_style.as_deref()),
                (Some("DC RuleFam"), Some("Bold")),
                "{label} must resolve to the original family"
            );
        }
    }

    /// The label's face as compose picks it: the paragraph's, under the rule's character style,
    /// under the bullet font.
    fn rule_face(doc: &Document, para: &str, rule: &str, bullet: bool) -> Pair {
        let (pp, base) = doc.styles.resolve_para_style(para);
        let cp = doc.styles.resolve_char(&base, &designcraft_doc::CharFormat { style: rule.into(), over: Default::default() });
        let family = Some(pp.bullet_font).filter(|f| bullet && !f.is_empty());
        let style = Some(pp.bullet_font_style).filter(|s| family.is_some() && !s.is_empty());
        (family.unwrap_or(cp.font_family), style.unwrap_or(cp.font_style))
    }

    #[test]
    fn idml_inherited_rules_are_compensated_for_the_child_paragraph_family() {
        add_font(&[(1, "DC InhFam"), (2, "Bold"), (6, "DCInhFam-Bold")]);
        add_font(&[(1, "DC InhFam Book"), (2, "Regular"), (6, "DCInhFamBook-Regular")]);
        add_font(&[(1, "DC InhOther"), (2, "Regular"), (6, "DCInhOther-Regular")]);
        add_font(&[(1, "DC InhOther"), (2, "Bold"), (6, "DCInhOther-Bold")]);
        let fonts = fonts_xml(&[("DC InhFam", "Book", "DCInhFamBook-Regular"), ("DC InhFam", "Bold", "DCInhFam-Bold")]);

        let mut parent = para_style("InhParent", None, Some("DC InhFam"), Some("Book"));
        parent.para.drop_cap_style = Some("InhBold".into());
        parent.para.nested_styles = Some(vec![designcraft_doc::NestedStyle { style: "InhBold".into(), ..Default::default() }]);
        parent.para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "InhBold".into(), pattern: "b".into() }]);
        parent.para.nested_line_styles = Some(vec![designcraft_doc::NestedLineStyle { style: "InhBold".into(), lines: 1 }]);
        parent.para.bullet_char_style = Some("InhBold".into());
        parent.para.number_char_style = Some("InhBold".into());
        // The child comes first, so its parent must be compensated before it all the same.
        let child = para_style("InhChild", Some("InhParent"), Some("DC InhOther"), Some("Regular"));
        let bold = char_style("InhBold", None, Some("Bold"));

        let mut doc = font_doc(vec![child, parent], vec![bold], "abc", &["InhChild"], vec![run(3, "", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        for (para, family) in [("InhChild", "DC InhOther"), ("InhParent", "DC InhFam")] {
            let pp = doc.styles.resolve_para_style(para).0;
            for (label, rule) in [
                ("drop cap", pp.drop_cap_style.as_str()),
                ("nested", pp.nested_styles[0].style.as_str()),
                ("GREP", pp.grep_styles[0].style.as_str()),
                ("nested line", pp.nested_line_styles[0].style.as_str()),
                ("bullet", pp.bullet_char_style.as_str()),
                ("number", pp.number_char_style.as_str()),
            ] {
                assert_eq!(rule_face(&doc, para, rule, false), pair(family, "Bold"), "{para}: {label}");
            }
        }
    }

    #[test]
    fn idml_bullet_rule_is_compensated_for_the_bullet_font() {
        add_font(&[(1, "DC BulA"), (2, "Regular"), (6, "DCBulA-Regular")]);
        add_font(&[(1, "DC BulB"), (2, "Regular"), (6, "DCBulB-Regular")]);
        add_font(&[(1, "DC BulD"), (2, "Heavy"), (6, "DCBulD-Heavy")]);
        add_font(&[(1, "DC BulC"), (2, "Bold"), (6, "DCBulC-Bold")]);
        add_font(&[(1, "DC BulC"), (2, "Heavy"), (6, "DCBulC-Heavy")]);
        let fonts = fonts_xml(&[("DC BulA", "Regular", "DCBulB-Regular"), ("DC BulA", "Bold", "DCBulD-Heavy")]);

        let mut para = para_style("BulPara", None, Some("DC BulA"), Some("Regular"));
        para.para.bullet_font = Some("DC BulC".into());
        para.para.bullet_font_style = Some(String::new());
        para.para.bullet_char_style = Some("BulBold".into());
        // Its own bullet font, the parent's character style: A's Bold is D Heavy for this one.
        let mut child = para_style("BulChild", Some("BulPara"), None, None);
        child.para.bullet_font = Some(String::new());
        let bold = char_style("BulBold", None, Some("Bold"));

        let mut doc = font_doc(vec![para, child], vec![bold], "a", &["BulPara"], vec![run(1, "", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        for (name, face) in [("BulPara", pair("DC BulC", "Bold")), ("BulChild", pair("DC BulD", "Heavy"))] {
            let rule = doc.styles.resolve_para_style(name).0.bullet_char_style;
            assert_eq!(rule_face(&doc, name, &rule, true), face, "{name}");
        }
    }

    #[test]
    fn idml_compensated_rules_keep_the_original_based_on_depth() {
        add_font(&[(1, "DC DeepFam"), (2, "Bold"), (6, "DCDeepFam-Bold")]);
        add_font(&[(1, "DC DeepFam Book"), (2, "Regular"), (6, "DCDeepFamBook-Regular")]);
        add_font(&[(1, "DC DeepOther"), (2, "Regular"), (6, "DCDeepOther-Regular")]);
        add_font(&[(1, "DC DeepOther"), (2, "Bold"), (6, "DCDeepOther-Bold")]);
        let fonts = fonts_xml(&[("DC DeepFam", "Book", "DCDeepFamBook-Regular"), ("DC DeepFam", "Bold", "DCDeepFam-Bold")]);

        // P32's chain is P32 to P1, so P0's rule never reached it, though it reaches P31.
        let mut styles = vec![para_style("Deep0", None, Some("DC DeepFam"), Some("Book"))];
        styles[0].para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "DeepBold".into(), pattern: "b".into() }]);
        styles.push(para_style("Deep1", Some("Deep0"), Some("DC DeepOther"), Some("Regular")));
        for i in 2..=32 {
            styles.push(para_style(&format!("Deep{i}"), Some(&format!("Deep{}", i - 1)), None, None));
        }
        let bold = char_style("DeepBold", None, Some("Bold"));

        let mut doc = font_doc(styles, vec![bold], "abc", &["Deep32"], vec![run(3, "", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        let last = doc.styles.resolve_para_style("Deep31").0;
        assert_eq!(rule_face(&doc, "Deep31", &last.grep_styles[0].style, false), pair("DC DeepOther", "Bold"));
        assert_eq!(doc.styles.resolve_para_style("Deep32").0.grep_styles, vec![], "Deep32 had no GREP style");
    }

    #[test]
    fn idml_compensated_inherited_rules_follow_their_parent() {
        add_font(&[(1, "DC LinkFam"), (2, "Bold"), (6, "DCLinkFam-Bold")]);
        add_font(&[(1, "DC LinkFam Book"), (2, "Regular"), (6, "DCLinkFamBook-Regular")]);
        add_font(&[(1, "DC LinkOther"), (2, "Regular"), (6, "DCLinkOther-Regular")]);
        add_font(&[(1, "DC LinkOther"), (2, "Bold"), (6, "DCLinkOther-Bold")]);
        add_font(&[(1, "DC LinkThird"), (2, "Regular"), (6, "DCLinkThird-Regular")]);
        add_font(&[(1, "DC LinkThird"), (2, "Bold"), (6, "DCLinkThird-Bold")]);
        let fonts = fonts_xml(&[("DC LinkFam", "Book", "DCLinkFamBook-Regular"), ("DC LinkFam", "Bold", "DCLinkFam-Bold")]);

        let grep = |style: &str| Some(vec![designcraft_doc::GrepStyle { style: style.into(), pattern: "b".into() }]);
        let mut parent = para_style("LinkParent", None, Some("DC LinkFam"), Some("Book"));
        parent.para.drop_cap_style = Some("LinkBold".into());
        parent.para.nested_styles = Some(vec![designcraft_doc::NestedStyle { style: "LinkBold".into(), ..Default::default() }]);
        parent.para.grep_styles = grep("LinkBold");
        parent.para.nested_line_styles = Some(vec![designcraft_doc::NestedLineStyle { style: "LinkBold".into(), lines: 1 }]);
        parent.para.bullet_char_style = Some("LinkBold".into());
        parent.para.number_char_style = Some("LinkBold".into());
        let child = para_style("LinkChild", Some("LinkParent"), Some("DC LinkOther"), Some("Regular"));
        let grandchild = para_style("LinkGrandchild", Some("LinkChild"), Some("DC LinkThird"), Some("Regular"));
        let own = para_style("LinkOwn", Some("LinkParent"), Some("DC LinkOther"), Some("Regular"));
        let bold = char_style("LinkBold", None, Some("Bold"));

        let mut doc = font_doc(vec![parent, child, grandchild, own], vec![bold], "abc", &["LinkChild"], vec![run(3, "", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);
        let mut s = Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        s.edit(|d, _| {
            d.styles = doc.styles.clone();
            Ok(())
        })
        .unwrap();
        let edit = |s: &mut Session, name: &str, para: serde_json::Value| {
            s.execute("style.paragraph.edit", &serde_json::json!({"name": name, "para": para})).unwrap();
        };
        let rules = |s: &Session, name: &str| {
            let pp = s.doc().unwrap().doc.styles.resolve_para_style(name).0;
            (pp.drop_cap_style, pp.nested_styles, pp.grep_styles, pp.nested_line_styles, pp.bullet_char_style, pp.number_char_style)
        };
        // A rule the child is given itself stays, and renaming a character style keeps the link.
        // Sending back what it already shows gives it nothing (see the resend test).
        edit(&mut s, "LinkOwn", serde_json::json!({"grepStyles": [{"style": "LinkBold", "pattern": "z"}]}));
        s.execute("style.character.edit", &serde_json::json!({"name": "LinkBold", "rename": "LinkStrong"})).unwrap();
        let grandchild_rules = rules(&s, "LinkGrandchild");
        assert!(!grandchild_rules.2.is_empty());
        edit(&mut s, "LinkParent", serde_json::json!({"leftIndent": 3}));
        assert_eq!(rules(&s, "LinkGrandchild"), grandchild_rules, "an edit of something else leaves the rules");

        edit(
            &mut s,
            "LinkParent",
            serde_json::json!({"dropCapStyle": "", "nestedStyles": [], "grepStyles": [], "nestedLineStyles": [],
                "bulletCharStyle": "", "numberCharStyle": ""}),
        );
        for name in ["LinkChild", "LinkGrandchild"] {
            assert_eq!(rules(&s, name), rules(&s, "LinkParent"), "{name}");
        }
        assert_eq!((rules(&s, "LinkOwn").2[0].style.as_str(), rules(&s, "LinkOwn").2[0].pattern.as_str()), ("LinkStrong", "z"));
        assert_eq!(rules(&s, "LinkOwn").0, "", "the rules it only inherits go all the same");
    }

    /// Paragraph style R3P (remapped to another family) with a GREP rule in bold, its child R3Q in
    /// a family of its own, and the styles of a PostScript-name import of them in a session.
    fn r3_session() -> Session {
        r3_session_with_child("DC R3C", "Regular")
    }

    /// [`r3_session`] with R3Q in `family` `style`; `DC R3D` `Book` is remapped as R3P's is.
    fn r3_session_with_child(family: &str, style: &str) -> Session {
        add_font(&[(1, "DC R3A"), (2, "Bold"), (6, "DCR3A-Bold")]);
        add_font(&[(1, "DC R3A Book"), (2, "Regular"), (6, "DCR3ABook-Regular")]);
        add_font(&[(1, "DC R3C"), (2, "Regular"), (6, "DCR3C-Regular")]);
        add_font(&[(1, "DC R3C"), (2, "Bold"), (6, "DCR3C-Bold")]);
        add_font(&[(1, "DC R3D"), (2, "Bold"), (6, "DCR3D-Bold")]);
        add_font(&[(1, "DC R3D Book"), (2, "Regular"), (6, "DCR3DBook-Regular")]);
        let fonts = fonts_xml(&[
            ("DC R3A", "Book", "DCR3ABook-Regular"),
            ("DC R3A", "Bold", "DCR3A-Bold"),
            ("DC R3D", "Book", "DCR3DBook-Regular"),
            ("DC R3D", "Bold", "DCR3D-Bold"),
        ]);
        let mut parent = para_style("R3P", None, Some("DC R3A"), Some("Book"));
        parent.para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "R3Bold".into(), pattern: "b".into() }]);
        let child = para_style("R3Q", Some("R3P"), Some(family), Some(style));
        let bold = char_style("R3Bold", None, Some("Bold"));
        let other = char_style("R3Other", None, None);
        let mut doc = font_doc(vec![parent, child], vec![bold, other], "abc", &["R3Q"], vec![run(3, "", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);
        let mut s = Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        s.edit(|d, _| {
            d.styles = doc.styles.clone();
            Ok(())
        })
        .unwrap();
        s
    }

    fn grep_of(s: &Session, name: &str) -> (String, String) {
        let pp = s.doc().unwrap().doc.styles.resolve_para_style(name).0;
        (pp.grep_styles[0].style.clone(), pp.grep_styles[0].pattern.clone())
    }

    #[test]
    fn idml_compensated_rule_keeps_its_fonts_through_a_parent_pattern_edit() {
        let mut s = r3_session();
        let (parent_style, _) = grep_of(&s, "R3P");
        let (child_style, _) = grep_of(&s, "R3Q");
        assert_ne!(parent_style, child_style);
        // The panel shows the stand-in, so an edit sends it back.
        let grep = serde_json::json!([{"style": parent_style, "pattern": "x"}]);
        s.execute("style.paragraph.edit", &serde_json::json!({"name": "R3P", "para": {"grepStyles": grep}})).unwrap();
        assert_eq!(grep_of(&s, "R3P"), (parent_style, "x".into()));
        assert_eq!(grep_of(&s, "R3Q"), (child_style.clone(), "x".into()));
        assert_eq!(rule_face(&s.doc().unwrap().doc, "R3Q", &child_style, false), pair("DC R3C", "Bold"));
        // A rule that needs nothing of the child's own is inherited again.
        let grep = serde_json::json!([{"style": "R3Other", "pattern": "x"}]);
        s.execute("style.paragraph.edit", &serde_json::json!({"name": "R3P", "para": {"grepStyles": grep}})).unwrap();
        assert_eq!(grep_of(&s, "R3Q"), ("R3Other".into(), "x".into()));
        assert_eq!(s.doc().unwrap().doc.styles.para("R3Q").unwrap().para.grep_styles, None);
    }

    #[test]
    fn idml_compensated_rule_follows_a_deleted_character_style_replacement() {
        let mut s = r3_session();
        // Deleting a dedicated style leaves its replacement where it stood.
        let (parent_style, _) = grep_of(&s, "R3P");
        s.execute("style.character.delete", &serde_json::json!({"name": parent_style, "replaceWith": "R3Other"})).unwrap();
        assert_eq!(grep_of(&s, "R3P").0, "R3Other");
        // A child's own stand-in too, rather than falling back to its parent's.
        let mut s = r3_session_with_child("DC R3D", "Book");
        let (parent_style, _) = grep_of(&s, "R3P");
        let (child_style, _) = grep_of(&s, "R3Q");
        assert!(child_style != parent_style && child_style != "R3Bold", "{child_style}");
        s.execute("style.character.delete", &serde_json::json!({"name": child_style, "replaceWith": "R3Other"})).unwrap();
        assert_eq!(grep_of(&s, "R3Q").0, "R3Other");
        assert_eq!(grep_of(&s, "R3P").0, parent_style);
        let mut s = r3_session();
        s.execute("style.character.delete", &serde_json::json!({"name": "R3Bold", "replaceWith": "R3Other"})).unwrap();
        assert_eq!(grep_of(&s, "R3P").0, "R3Other");
        assert_eq!(grep_of(&s, "R3Q").0, "R3Other");
    }

    #[test]
    fn idml_compensated_rules_keep_their_link_through_place() {
        let s = r3_session();
        let child_style = grep_of(&s, "R3Q").0;
        let mut from = Session::new();
        from.execute("file.new", &serde_json::json!({})).unwrap();
        from.execute("frame.create", &serde_json::json!({"rect": [72, 72, 400, 200], "content": "text", "text": "abc"})).unwrap();
        let mut src = (*from.doc().unwrap().doc).clone();
        src.styles = s.doc().unwrap().doc.styles.clone();
        let bytes = crate::cmd::file::to_bytes(&src).unwrap();
        let mut to = Session::new();
        to.execute("file.new", &serde_json::json!({})).unwrap();
        to.execute("file.place", &serde_json::json!({"base64": crate::cmd::base64_encode(&bytes), "name": "r3.designcraft"})).unwrap();
        assert_eq!(grep_of(&to, "R3Q").0, child_style);
        to.execute("style.paragraph.edit", &serde_json::json!({"name": "R3P", "para": {"grepStyles": []}})).unwrap();
        assert!(to.doc().unwrap().doc.styles.resolve_para_style("R3Q").0.grep_styles.is_empty());
    }

    #[test]
    fn idml_place_leaves_a_mapping_to_a_name_the_destination_holds_as_an_ordinary_style() {
        let s = r3_session_with_child("DC R3D", "Book");
        let child_style = grep_of(&s, "R3Q").0;
        assert!(s.doc().unwrap().doc.styles.stand_ins.contains(&child_style), "{child_style}");
        let mut from = Session::new();
        from.execute("file.new", &serde_json::json!({})).unwrap();
        from.execute("frame.create", &serde_json::json!({"rect": [72, 72, 400, 200], "content": "text", "text": "abc"})).unwrap();
        let mut src = (*from.doc().unwrap().doc).clone();
        src.styles = s.doc().unwrap().doc.styles.clone();
        let bytes = crate::cmd::file::to_bytes(&src).unwrap();
        let mut to = Session::new();
        to.execute("file.new", &serde_json::json!({})).unwrap();
        to.execute("style.character.create", &serde_json::json!({"name": child_style})).unwrap();
        to.execute("file.place", &serde_json::json!({"base64": crate::cmd::base64_encode(&bytes), "name": "r3.designcraft"})).unwrap();
        assert_ne!(grep_of(&to, "R3Q").0, child_style);
    }

    #[test]
    fn idml_reused_stand_in_keeps_its_own_original_fonts() {
        add_font(&[(1, "DC SnapFam"), (2, "Bold"), (6, "DCSnapFam-Bold")]);
        add_font(&[(1, "DC SnapFam Book"), (2, "Regular"), (6, "DCSnapFamBook-Regular")]);
        let fonts = fonts_xml(&[("DC SnapFam", "Book", "DCSnapFamBook-Regular"), ("DC SnapFam", "Bold", "DCSnapFam-Bold")]);
        let mut para = para_style("SnapPara", None, Some("DC SnapFam"), Some("Book"));
        para.para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "SnapBold".into(), pattern: "b".into() }]);
        let bold = char_style("SnapBold", None, Some("Bold"));
        let mut first = font_doc(vec![para.clone()], vec![bold.clone()], "abc", &["SnapPara"], vec![run(3, "", None)]);
        resolve_idml_postscript_fonts(&mut first, &fonts, 0);
        let name = first.styles.resolve_para_style("SnapPara").0.grep_styles[0].style.clone();
        let stand_in = first.styles.char_style(&name).unwrap().clone();
        assert_eq!(stand_in.chars.font_family.as_deref(), Some("DC SnapFam"));

        // The file applies the stand-in itself to text of another family.
        let other = para_style("SnapOther", None, Some("DC SnapElse"), Some("Regular"));
        let mut doc = font_doc(vec![para, other], vec![bold, stand_in], "abc", &["SnapOther"], vec![run(3, &name, None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);
        assert_eq!(drawn_fonts(&doc)[0].0, "DC SnapFam");
    }

    #[test]
    fn idml_local_bullet_number_and_line_rules_are_compensated() {
        add_font(&[(1, "DC LocFam"), (2, "Bold"), (6, "DCLocFam-Bold")]);
        add_font(&[(1, "DC LocFam Book"), (2, "Regular"), (6, "DCLocFamBook-Regular")]);
        let fonts = fonts_xml(&[("DC LocFam", "Book", "DCLocFamBook-Regular"), ("DC LocFam", "Bold", "DCLocFam-Bold")]);
        let para = para_style("LocPara", None, Some("DC LocFam"), Some("Book"));
        let bold = char_style("LocBold", None, Some("Bold"));
        let mut doc = font_doc(vec![para], vec![bold], "abc", &["LocPara"], vec![run(3, "", None)]);
        for st in doc.stories.values_mut() {
            let p = &mut Arc::make_mut(st).paras[0].para;
            p.bullet_char_style = Some("LocBold".into());
            p.number_char_style = Some("LocBold".into());
            p.nested_line_styles = Some(vec![designcraft_doc::NestedLineStyle { style: "LocBold".into(), lines: 1 }]);
        }
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);
        let local = doc.stories.values().next().unwrap().paras[0].clone();
        let (pp, base) = doc.styles.resolve_para(&local);
        for (label, rule) in [("bullet", &pp.bullet_char_style), ("number", &pp.number_char_style), ("line", &pp.nested_line_styles[0].style)] {
            let cp = doc.styles.resolve_char(&base, &designcraft_doc::CharFormat { style: rule.clone(), over: Default::default() });
            assert_eq!((cp.font_family, cp.font_style), pair("DC LocFam", "Bold"), "{label}");
        }
    }

    #[test]
    fn idml_reset_to_base_drops_the_styles_stand_ins() {
        let mut s = r3_session();
        assert_ne!(grep_of(&s, "R3Q").0, grep_of(&s, "R3P").0);
        s.execute("style.paragraph.edit", &serde_json::json!({"name": "R3Q", "resetToBase": true})).unwrap();
        assert_eq!(grep_of(&s, "R3Q"), grep_of(&s, "R3P"));
        assert!(!s.doc().unwrap().doc.styles.rule_names.contains_key("R3Q"));
    }

    #[test]
    fn idml_reset_to_base_reads_a_resent_stand_in_as_its_authored_style() {
        let mut s = r3_session_with_child("DC R3D", "Book");
        let stand_in = grep_of(&s, "R3Q").0;
        assert!(stand_in != "R3Bold" && stand_in != grep_of(&s, "R3P").0, "{stand_in}");
        let grep = serde_json::json!([{"style": stand_in, "pattern": "x"}]);
        s.execute("style.paragraph.edit", &serde_json::json!({"name": "R3Q", "resetToBase": true, "para": {"grepStyles": grep}})).unwrap();
        let st = &s.doc().unwrap().doc.styles;
        let own = st.para("R3Q").unwrap().para.grep_styles.clone().unwrap();
        assert_eq!((own[0].style.as_str(), own[0].pattern.as_str()), ("R3Bold", "x"));
        assert!(!st.rule_names.contains_key("R3Q"));
        assert_eq!(grep_of(&s, "R3Q"), (grep_of(&s, "R3P").0, "x".into()));
    }

    #[test]
    fn idml_a_paragraphs_own_bullet_font_draws_over_an_inherited_compensated_bullet_rule() {
        add_font(&[(1, "DC PrbFam"), (2, "Bold"), (6, "DCPrbFam-Bold")]);
        add_font(&[(1, "DC PrbFam Book"), (2, "Regular"), (6, "DCPrbFamBook-Regular")]);
        add_font(&[(1, "DC PrbBul"), (2, "Light"), (6, "DCPrbBul-Light")]);
        let fonts = fonts_xml(&[("DC PrbFam", "Book", "DCPrbFamBook-Regular"), ("DC PrbFam", "Bold", "DCPrbFam-Bold")]);
        let mut para = para_style("PrbPara", None, Some("DC PrbFam"), Some("Book"));
        para.para.bullet_char_style = Some("PrbBold".into());
        let bold = char_style("PrbBold", None, Some("Bold"));
        let mut doc = font_doc(vec![para], vec![bold], "abc", &["PrbPara"], vec![run(3, "", None)]);
        for st in doc.stories.values_mut() {
            let p = &mut Arc::make_mut(st).paras[0].para;
            p.bullet_font = Some("DC PrbBul".into());
            p.bullet_font_style = Some("Light".into());
        }
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);
        let local = doc.stories.values().next().unwrap().paras[0].clone();
        let (pp, base) = doc.styles.resolve_para(&local);
        assert_ne!(pp.bullet_char_style, "PrbBold", "the style's rule is compensated");
        // As compose draws the label: the rule's style, then the bullet font over it.
        let cp = doc.styles.resolve_char(&base, &designcraft_doc::CharFormat { style: pp.bullet_char_style.clone(), over: Default::default() });
        let family = if pp.bullet_font.is_empty() { cp.font_family } else { pp.bullet_font.clone() };
        let style = if pp.bullet_font.is_empty() || pp.bullet_font_style.is_empty() { cp.font_style } else { pp.bullet_font_style.clone() };
        assert_eq!((family, style), pair("DC PrbBul", "Light"));
    }

    #[test]
    fn idml_compensated_rule_resent_by_the_child_still_follows_its_parent() {
        let mut s = r3_session();
        let grep = serde_json::json!([{"style": grep_of(&s, "R3Q").0, "pattern": "b"}]);
        s.execute("style.paragraph.edit", &serde_json::json!({"name": "R3Q", "para": {"grepStyles": grep}})).unwrap();
        assert_eq!(s.doc().unwrap().doc.styles.para("R3Q").unwrap().para.grep_styles, None);
        s.execute("style.paragraph.edit", &serde_json::json!({"name": "R3P", "para": {"grepStyles": []}})).unwrap();
        assert!(s.doc().unwrap().doc.styles.resolve_para_style("R3Q").0.grep_styles.is_empty());
    }

    #[test]
    fn idml_compensated_child_follows_its_parent_after_export_and_reimport() {
        let s = r3_session();
        let bytes = designcraft_idml::export_idml(&s.doc().unwrap().doc);
        let back = import_idml_linking(&bytes, None).unwrap().0;
        let name = back.styles.resolve_para_style("R3Q").0.grep_styles[0].style.clone();
        assert_eq!(rule_face(&back, "R3Q", &name, false), pair("DC R3C", "Bold"));
        // The parent keeps its own face too, though every font of the file is now installed.
        let parent = back.styles.resolve_para_style("R3P").0.grep_styles[0].style.clone();
        assert_eq!(rule_face(&back, "R3P", &parent, false), pair("DC R3A", "Bold"));
        let again = import_idml_linking(&designcraft_idml::export_idml(&back), None).unwrap().0;
        let copies: Vec<_> = again.styles.character.iter().filter(|c| c.name.ends_with(" 2)")).map(|c| &c.name).collect();
        assert!(copies.is_empty(), "{copies:?}");
    }

    #[test]
    fn idml_compensation_reuses_a_stand_in_already_in_the_file() {
        add_font(&[(1, "DC ReuseFam"), (2, "Bold"), (6, "DCReuseFam-Bold")]);
        add_font(&[(1, "DC ReuseFam Book"), (2, "Regular"), (6, "DCReuseFamBook-Regular")]);
        let fonts = fonts_xml(&[("DC ReuseFam", "Book", "DCReuseFamBook-Regular"), ("DC ReuseFam", "Bold", "DCReuseFam-Bold")]);
        let mut para = para_style("ReusePara", None, Some("DC ReuseFam"), Some("Book"));
        para.para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "ReuseBold".into(), pattern: "b".into() }]);
        let bold = char_style("ReuseBold", None, Some("Bold"));
        let mut first = font_doc(vec![para.clone()], vec![bold.clone()], "abc", &["ReusePara"], vec![run(3, "", None)]);
        resolve_idml_postscript_fonts(&mut first, &fonts, 0);
        let name = first.styles.resolve_para_style("ReusePara").0.grep_styles[0].style.clone();
        let stand_in = first.styles.char_style(&name).unwrap().clone();

        // A file carries the stand-in as an ordinary style.
        let mut doc = font_doc(vec![para], vec![bold, stand_in], "abc", &["ReusePara"], vec![run(3, "", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);
        assert_eq!(doc.styles.resolve_para_style("ReusePara").0.grep_styles[0].style, name);
        assert_eq!(doc.styles.character.len(), first.styles.character.len());
        assert!(doc.styles.stand_ins.contains(&name));
    }

    #[test]
    fn idml_renaming_a_paragraph_style_drops_a_stale_entry_under_the_new_name() {
        let mut s = r3_session();
        s.execute("style.paragraph.create", &serde_json::json!({"name": "Plain"})).unwrap();
        s.edit(|d, _| {
            let st = d.styles_mut();
            let names = st.rule_names.get("R3P").cloned().unwrap_or_default();
            st.rule_names.insert("Renamed".into(), names);
            Ok(())
        })
        .unwrap();
        s.execute("style.paragraph.edit", &serde_json::json!({"name": "Plain", "rename": "Renamed"})).unwrap();
        assert!(!s.doc().unwrap().doc.styles.rule_names.contains_key("Renamed"));
    }

    #[test]
    fn idml_deleting_a_paragraph_style_drops_its_entry() {
        let mut s = r3_session();
        assert!(s.doc().unwrap().doc.styles.rule_names.contains_key("R3Q"));
        s.execute("style.paragraph.delete", &serde_json::json!({"name": "R3Q"})).unwrap();
        assert!(!s.doc().unwrap().doc.styles.rule_names.contains_key("R3Q"));
    }

    #[test]
    fn idml_rule_names_come_along_with_adopted_styles() {
        let s = r3_session();
        let src = (*s.doc().unwrap().doc).clone();
        let mut to = Session::new();
        to.execute("file.new", &serde_json::json!({})).unwrap();
        let mut doc = (*to.doc().unwrap().doc).clone();
        let mut story = designcraft_doc::Story::with_text(designcraft_doc::StoryId(99), "abc", Default::default());
        story.paras[0].style = "R3Q".into();
        doc.adopt_text_styles_and_swatches(&src, &mut story).unwrap();
        let name = grep_of(&s, "R3P").0;
        let adopted = doc.styles.resolve_para_style("R3P").0.grep_styles[0].style.clone();
        assert_eq!(adopted, name);
        assert!(doc.styles.char_style(&name).is_some(), "the dedicated style came along");
    }

    #[test]
    fn idml_compensated_rule_in_a_based_on_cycle_survives_a_later_edit() {
        add_font(&[(1, "DC CycA"), (2, "Bold"), (6, "DCCycA-Bold")]);
        add_font(&[(1, "DC CycA Book"), (2, "Regular"), (6, "DCCycABook-Regular")]);
        add_font(&[(1, "DC CycC"), (2, "Regular"), (6, "DCCycC-Regular")]);
        add_font(&[(1, "DC CycC"), (2, "Bold"), (6, "DCCycC-Bold")]);
        let fonts = fonts_xml(&[("DC CycA", "Book", "DCCycABook-Regular"), ("DC CycA", "Bold", "DCCycA-Bold")]);
        let mut first = para_style("CycFirst", Some("CycSecond"), Some("DC CycA"), Some("Book"));
        first.para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "CycBold".into(), pattern: "b".into() }]);
        let second = para_style("CycSecond", Some("CycFirst"), Some("DC CycC"), Some("Regular"));
        let bold = char_style("CycBold", None, Some("Bold"));
        let mut doc = font_doc(vec![first, second], vec![bold], "abc", &["CycSecond"], vec![run(3, "", None)]);
        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);
        let mut s = Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        s.edit(|d, _| {
            d.styles = doc.styles.clone();
            Ok(())
        })
        .unwrap();
        let before = grep_of(&s, "CycSecond");
        s.execute("style.paragraph.edit", &serde_json::json!({"name": "CycFirst", "para": {"leftIndent": 3}})).unwrap();
        assert_eq!(grep_of(&s, "CycSecond"), before);
        assert_eq!(rule_face(&s.doc().unwrap().doc, "CycSecond", &before.0, false), pair("DC CycC", "Bold"));
    }

    #[test]
    fn idml_nested_endnote_inside_footnote_resolves_fonts() {
        add_font(&[(1, "DC NestedEndFam Actual"), (2, "Regular"), (6, "DCNestedEndFam-Regular")]);
        assert_eq!(
            designcraft_fonts::FontDb::global().postscript_face("DCNestedEndFam-Regular"),
            Some(("DC NestedEndFam Actual".to_string(), "Regular".to_string()))
        );
        let fonts = fonts_xml(&[("DC NestedEndFam", "Regular", "DCNestedEndFam-Regular")]);

        let mut doc = font_doc(vec![], vec![], "body", &[designcraft_doc::BASIC_PARAGRAPH], vec![run(4, "", None)]);
        let mut endnote_story = designcraft_doc::Story::with_text(designcraft_doc::StoryId(99), "end", Default::default());
        endnote_story.chars[0].format.over.font_family = Some("DC NestedEndFam".into());
        endnote_story.chars[0].format.over.font_style = Some("Regular".into());

        let mut footnote_story = designcraft_doc::Story::with_text(designcraft_doc::StoryId(98), "fn", Default::default());
        footnote_story.endnotes.push(Arc::new(designcraft_doc::Footnote { id: 2, text: endnote_story }));

        let st = Arc::make_mut(doc.stories.values_mut().next().unwrap());
        st.notes.push(Arc::new(designcraft_doc::Footnote { id: 1, text: footnote_story }));

        let mut visited = 0usize;
        Arc::make_mut(doc.stories.values_mut().next().unwrap()).for_each_text_mut(&mut |_| visited += 1);
        assert_eq!(visited, 3, "for_each_text_mut must visit story, footnote, and nested endnote");

        resolve_idml_postscript_fonts(&mut doc, &fonts, 0);

        let st_after = doc.stories.values().next().unwrap();
        let end_after = &st_after.notes[0].text.endnotes[0].text;
        assert_eq!(
            end_after.chars[0].format.over.font_family.as_deref(),
            Some("DC NestedEndFam Actual"),
            "endnote nested inside a footnote must have its font resolved"
        );
    }

    #[test]
    fn idml_fonts_xml_keeps_resolved_style_instead_of_subset_document_font() {
        add_font(&[(1, "DC KeepInstalled"), (2, "Regular"), (6, "DCKeepInstalled-OtherPS")]);
        let root = std::env::temp_dir().join(format!("dc-keep-installed-{}", std::process::id()));
        let folder = root.join(designcraft_fonts::DOCUMENT_FONTS_FOLDER);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&folder).unwrap();
        let subset_bytes = designcraft_fonts::testing::font_with_names(
            &[(1, "ABCDEF+DCKeepInstalled-Regular"), (2, "Regular"), (6, "ABCDEF+DCKeepInstalled-Regular")],
            &['a'],
        )
        .unwrap();
        std::fs::write(folder.join("DCKeepInstalled-Regular.ttf"), subset_bytes).unwrap();

        let db = designcraft_fonts::FontDb::global();
        let loaded = db.load_document_fonts(&folder, &|_| Ok(()));
        let fonts = fonts_xml(&[("DC KeepInstalled", "Regular", "DCKeepInstalled-Regular")]);
        let para = para_style("KeepPara", None, Some("DC KeepInstalled"), Some("Regular"));
        let mut doc = font_doc(vec![para], vec![], "abc", &["KeepPara"], vec![run(3, "", None)]);

        resolve_idml_postscript_fonts(&mut doc, &fonts, loaded.scope);
        db.close_scope(loaded.scope);
        let _ = std::fs::remove_dir_all(&root);

        let para_after = doc.styles.paragraph.iter().find(|p| p.name == "KeepPara").unwrap();
        assert_eq!(
            (para_after.chars.font_family.as_deref(), para_after.chars.font_style.as_deref()),
            (Some("DC KeepInstalled"), Some("Regular")),
            "existing family+style must not be remapped to a PDF subset in Document fonts"
        );
    }
}
