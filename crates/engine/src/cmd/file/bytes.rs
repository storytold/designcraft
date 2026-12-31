#[cfg(test)]
use super::FAIL_TO_BYTES;
use super::{Document, EngineError, Result};

/// The document as `.designcraft` bytes, or an error when it can't be written; never an empty file.
pub fn to_bytes(d: &Document) -> Result<Vec<u8>> {
    save_bytes(d, None)
}

/// [`to_bytes`] with `preview` (PNG bytes) stored as the file's first-page picture.
fn save_bytes(d: &Document, preview: Option<&[u8]>) -> Result<Vec<u8>> {
    #[cfg(test)]
    if FAIL_TO_BYTES.with(std::cell::Cell::get) {
        return Err(EngineError::Other("could not write the document: injected failure".into()));
    }
    designcraft_format::save_with_preview(d, preview).map_err(|e| EngineError::Other(format!("could not write the document: {e}")))
}

/// `path` ending in `.designcraft`: the extension is added when it is missing or another one, so
/// the file opens from the file manager. A path without a file name is left for the write to fail.
pub fn with_document_extension(path: &str) -> String {
    let p = std::path::Path::new(path);
    let ext = p.extension().and_then(std::ffi::OsStr::to_str);
    if p.file_name().is_none() || ext.is_some_and(|e| craft_file_formats::from_extension(e) == Some(craft_file_formats::Format::DesignCraft)) {
        return path.to_string();
    }
    format!("{path}.{}", designcraft_format::EXTENSION)
}

/// `name` without a trailing `.designcraft` (any case): the title of a document opened from bytes
/// under its file name. Save, Save As and the File Name variable add the extension back, so a title
/// that kept it would name the file `Brochure.designcraft.designcraft`. A bare `.designcraft` stays.
pub(super) fn without_native_extension(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && craft_file_formats::from_extension(ext) == Some(craft_file_formats::Format::DesignCraft) => stem,
        _ => name,
    }
}

/// The document title for a saved file at `path`: its file name without a trailing `.designcraft`
/// or `.idml` extension (any case). `None` when `path` has no file name.
pub(super) fn title_from_path(path: &std::path::Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    let stem = match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && matches!(
                    craft_file_formats::from_extension(ext),
                    Some(craft_file_formats::Format::DesignCraft | craft_file_formats::Format::Idml)
                ) =>
        {
            stem
        }
        _ => &name,
    };
    (!stem.is_empty()).then(|| stem.to_string())
}

/// Whether `bytes` are a document `file.open` reads: a DesignCraft package or an IDML package.
/// The first [`DOCUMENT_SNIFF_BYTES`] of a file are enough for packages that start with their
/// `mimetype` entry, as both formats write them.
pub fn is_document(bytes: &[u8]) -> bool {
    matches!(
        craft_file_formats::detect("", bytes),
        Some(craft_file_formats::Format::DesignCraft | craft_file_formats::Format::DesignCraftJson | craft_file_formats::Format::Idml)
    )
}

/// How much of a file [`is_document`] needs to recognise a package by its `mimetype` entry.
pub const DOCUMENT_SNIFF_BYTES: u64 = 64 << 10;

/// How a refused lossy IDML save's error starts (see [`bytes_for_path`]).
pub const LOSSY_IDML_SAVE: &str = "saving as IDML would lose content";

/// The longer side of the first-page picture saved in the file, in pixels.
pub(super) const PREVIEW_PX: f64 = 320.0;

/// [`to_bytes`] with a picture of the first page (not of a hidden spread), which the start screen
/// shows next to the file in its recent files. A page that can't be drawn just leaves the picture out.
pub(super) fn to_bytes_with_preview(d: &Document, cache: &crate::Cache) -> Result<Vec<u8>> {
    let page = d.visible_pages(None).0.first().copied().unwrap_or(0);
    let preview = d.page_loc(page).and_then(|(si, pi)| {
        let b = d.spreads.get(si)?.pages.get(pi)?.bounds();
        let side = b.width().max(b.height());
        (side.is_finite() && side > 0.0).then_some(PREVIEW_PX / side)
    });
    let png = preview
        .and_then(|scale| designcraft_render::Renderer::new().render_page(d, cache, page, scale, false, &Default::default()))
        .map(|r| r.to_png());
    let bytes = save_bytes(d, png.as_deref())?;
    // `file.open` and `file.revert` refuse a longer file, so don't write one the app can't read back.
    if bytes.len() as u64 > crate::io::MAX_FILE_BYTES {
        return Err(EngineError::Other(format!("could not write the document: encoded file is longer than {} bytes", crate::io::MAX_FILE_BYTES)));
    }
    Ok(bytes)
}

/// The bytes a save to `path` writes: an IDML package (images embedded) for a `.idml` name, else
/// DesignCraft's own format with its first-page picture (Preferences › File Handling › Save
/// documents as). An IDML save that would lose content IDML can't hold (editorial notes,
/// endnotes, hyphenation exceptions, broken cell style links, the document's colour profiles, stored output
/// settings, settings of inks without a swatch, removed words, Compose Using, embedded presets, the trap presets assigned to pages) is refused unless `allow_loss`: the
/// save marks the document saved and drops its recovery copy, so the loss would be silent and for good. Also → the warnings an IDML export
/// gives (images written as links past the embedded-image limit, Bounding Box crops of PDFs that
/// can't be read, and hyphenation exceptions, embedded presets and trap preset assignments and broken cell style links that are not written).
pub fn bytes_for_path(d: &Document, path: &str, cache: &crate::Cache, allow_loss: bool) -> Result<(Vec<u8>, Vec<String>)> {
    match crate::SaveFormat::of_path(path) {
        crate::SaveFormat::Idml => {
            let lost = designcraft_idml::unwritten(d);
            if !allow_loss && !lost.is_empty() {
                let counted = [
                    (lost.editorial_notes, "editorial note(s)"),
                    (lost.hyphenation_exceptions, "hyphenation exception(s)"),
                    (lost.broken_cell_links, "broken style link(s) of table cells"),
                    (lost.output_settings, "kind(s) of stored output settings"),
                    (lost.ink_settings, "ink setting(s) of inks without a swatch"),
                    (lost.removed_words, "removed word(s)"),
                    (lost.presets, "embedded preset(s)"),
                    (lost.trap_assignments, "page(s) with a trap preset assigned"),
                ];
                let mut kinds: Vec<String> = counted.iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
                if lost.color_profiles {
                    kinds.push("the colour profiles and intents (the document's, and images set to Use Document Default)".into());
                }
                if lost.compose_using {
                    kinds.push("the Compose Using setting".into());
                }
                let mut losses = Vec::new();
                if let Some((last, rest)) = kinds.split_last() {
                    let kept = if rest.is_empty() { last.clone() } else { format!("{} or {last}", rest.join(", ")) };
                    losses.push(format!("IDML does not keep {kept}"));
                }
                if lost.endnotes > 0 {
                    losses.push(format!("{} endnote(s) become plain text", lost.endnotes));
                }
                return Err(EngineError::Other(format!("{LOSSY_IDML_SAVE}: {}; pass allowLoss to save anyway", losses.join(", and "))));
            }
            crate::cmd::interchange::idml_bytes(d, &designcraft_idml::ExportOptions::default())
        }
        crate::SaveFormat::Designcraft => Ok((to_bytes_with_preview(d, cache)?, Vec::new())),
    }
}

/// The path a save writes to: a `.idml` name as given (written as IDML, see [`bytes_for_path`]),
/// any other with the `.designcraft` extension added when it lacks it
/// ([`with_document_extension`]).
pub fn with_save_extension(path: &str) -> String {
    match crate::SaveFormat::of_path(path) {
        crate::SaveFormat::Idml => path.to_string(),
        crate::SaveFormat::Designcraft => with_document_extension(path),
    }
}

pub fn from_bytes(b: &[u8]) -> Result<Document> {
    load_bytes(b).map(|(d, _)| d)
}

/// Read `.designcraft` bytes and repair what a hand-edited file can get wrong without failing the
/// open, with a warning for each repair.
pub(super) fn load_bytes(b: &[u8]) -> Result<(Document, Vec<String>)> {
    let (mut d, renamed) = designcraft_format::load_with_renamed_cells(b).map_err(|e| EngineError::Other(e.to_string()))?;
    crate::cmd::links::keep_unedited(&mut d, &renamed);
    let mut warnings = d.fix_parent_bases();
    // Footnotes nest at most MAX_NOTE_DEPTH deep: a file's deeper notes are written into the
    // deepest note's text, as IDML export writes them.
    let folded = d.fold_deep_notes();
    if folded > 0 {
        warnings.push(designcraft_doc::notes::deep_notes_warning(folded));
    }
    // Nested footnotes are found by id alone: a hand-edited file may repeat one.
    d.fix_note_ids();
    warnings.extend(d.show_spreads_if_all_hidden());
    Ok((d, warnings))
}

pub use craft_mime::transfer::base64 as base64_encode;

pub fn base64_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0;
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        } as u32;
        buf = buf << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    out
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod extension_tests {
    use serde_json::json;

    use super::{is_document, with_document_extension};
    use crate::Session;

    #[test]
    fn the_document_extension_is_added_when_missing_or_different() {
        assert_eq!(with_document_extension("/a/Brochure"), "/a/Brochure.designcraft");
        assert_eq!(with_document_extension("/a/Brochure.idml"), "/a/Brochure.idml.designcraft");
        assert_eq!(with_document_extension("/a/v1.2 Brochure"), "/a/v1.2 Brochure.designcraft");
        assert_eq!(with_document_extension("/a/Brochure.DesignCraft"), "/a/Brochure.DesignCraft");
        assert_eq!(with_document_extension("/a/.."), "/a/..");
    }

    #[test]
    fn save_adds_the_extension_and_open_recognises_files_by_content() {
        let dir = std::env::temp_dir().join(format!("dc-file-extension-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();

        let bare = dir.join("Brochure");
        let written = dir.join("Brochure.designcraft");
        let r = s.execute("file.saveAs", &json!({"path": bare.to_string_lossy()})).unwrap();
        assert_eq!(r["path"], json!(written.to_string_lossy()), "{r}");
        assert!(written.is_file() && !bare.exists());
        assert_eq!(s.doc().unwrap().path.as_deref(), written.to_str());
        let r = s.execute("file.saveACopy", &json!({"path": dir.join("Copy").to_string_lossy()})).unwrap();
        assert_eq!(r["path"], json!(dir.join("Copy.designcraft").to_string_lossy()), "{r}");

        // A native file without the extension opens, and Save writes back to that same file.
        std::fs::rename(&written, &bare).unwrap();
        let mut t = Session::new();
        t.execute("file.open", &json!({"path": bare.to_string_lossy()})).unwrap();
        let r = t.execute("file.save", &json!({})).unwrap();
        assert_eq!(r["path"], json!(bare.to_string_lossy()), "{r}");
        assert!(!written.exists());

        // An IDML package without the extension opens as IDML, unsaved.
        let idml = dir.join("Package");
        std::fs::write(&idml, designcraft_idml::export_idml(&s.doc().unwrap().doc)).unwrap();
        assert!(is_document(&std::fs::read(&idml).unwrap()) && is_document(&std::fs::read(&bare).unwrap()));
        // The start of the file is enough.
        for path in [&idml, &bare] {
            let bytes = std::fs::read(path).unwrap();
            assert!(is_document(&bytes[..bytes.len().min(128)]), "{path:?}");
        }
        t.execute("file.open", &json!({"path": idml.to_string_lossy()})).unwrap();
        assert_eq!(t.doc().unwrap().path, None);

        let notes = dir.join("Notes");
        std::fs::write(&notes, b"plain text").unwrap();
        assert!(!is_document(b"plain text"));
        let e = t.execute("file.open", &json!({"path": notes.to_string_lossy()})).unwrap_err();
        assert!(e.to_string().contains("not a DesignCraft or IDML file"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod shared_base64_tests {
    use super::{base64_decode, base64_encode};

    #[test]
    fn serialization_encoding_preserves_all_bytes_and_padding() {
        let bytes: Vec<u8> = (0..=255).collect();
        for n in 0..=bytes.len() {
            let encoded = base64_encode(&bytes[..n]);
            assert_eq!(encoded.len(), n.div_ceil(3) * 4);
            assert!(!encoded.contains(['\r', '\n']));
            assert_eq!(base64_decode(&encoded), bytes[..n]);
        }
        assert_eq!(base64_encode(&[0xfb, 0xff, 0xff]), "+///");
    }
}
