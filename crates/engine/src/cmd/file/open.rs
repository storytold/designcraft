#[cfg(test)]
use super::bytes::{PREVIEW_PX, to_bytes};
use designcraft_color::cms::{self, DocProfile, Policy, ProfileKind};

use super::bytes::{base64_decode, load_bytes, without_native_extension};
use super::{Arc, Asset, AssetId, DocState, Document, EngineError, Result, Session, Value, bad, json, str_param};
use crate::cmd::edit::{ProfileChoice, profile_choices};
use crate::colormgmt::{Models, convert_document_colors};

pub(super) fn has_recent(s: &Session) -> std::result::Result<(), String> {
    if s.prefs.recent_files.is_empty() { Err("no recent files".into()) } else { Ok(()) }
}

/// A recent file's first-page picture as straight RGBA, for the start screen.
pub struct RecentPreview {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The most pixels a recent file's preview may have to be shown (its PNG is bounded by
/// `designcraft_format::MAX_PREVIEW_BYTES`, but a small PNG can claim a huge picture).
const MAX_PREVIEW_PIXELS: u64 = 1 << 24;

/// The picture a `.designcraft` file saved of its first page; None when the file is gone, isn't
/// ours, or was saved before files had one (it gets one when saved again).
pub fn recent_preview(path: &str) -> Option<RecentPreview> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Only the zip directory and the preview entry are read, not the whole document.
        let png = designcraft_format::read_preview(std::io::BufReader::new(crate::io::open(path).ok()?))?;
        // A preview is a small picture: one whose header claims more pixels than that isn't
        // decoded (a decode is bounded, but not at thumbnail size).
        let (w, h) = designcraft_images::pixel_size(&png)?;
        if u64::from(w).saturating_mul(u64::from(h)) > MAX_PREVIEW_PIXELS {
            return None;
        }
        let img = designcraft_images::decode_rgba(&png)?;
        let (width, height) = img.dimensions();
        Some(RecentPreview { width, height, rgba: img.into_raw() })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        None
    }
}

/// One File › Open Recent row: the path, its file name and whether it is still there.
pub(super) fn recent_entry(path: &str) -> Value {
    let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().to_string());
    #[cfg(not(target_arch = "wasm32"))]
    let exists = crate::io::is_file(path);
    #[cfg(target_arch = "wasm32")]
    let exists = false;
    json!({"path": path, "name": name, "exists": exists})
}

pub(super) fn file_open_recent(s: &mut Session, p: &Value) -> Result<Value> {
    let index =
        p.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad("file.openRecent", "missing `index`"))?;
    let path = s
        .prefs
        .recent_files
        .get(index)
        .cloned()
        .ok_or_else(|| bad("file.openRecent", format!("no recent file {index} (the list has {})", s.prefs.recent_files.len())))?;
    #[cfg(not(target_arch = "wasm32"))]
    if !crate::io::is_file(&path) {
        return Err(EngineError::Other(format!("{path} can't be found: it was moved, renamed or deleted, or its disk isn't connected")));
    }
    file_open(s, &json!({"path": path, "askProfiles": p.get("askProfiles"), "profiles": p.get("profiles")}))
}

/// `file.open`: the document opens and moves to the front of File › Open Recent.
pub(super) fn file_open(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path").ok_or_else(|| bad("file.open", "missing `path`"))?;
    // Refused before anything opens.
    profile_choices(p, "file.open", true)?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let read = match s.staged_open.take().filter(|r| r.path == path) {
            Some(read) => read,
            None => read_document(path, &std::sync::atomic::AtomicBool::new(false))?,
        };
        let r = install_document(s, read)?;
        open_profiles(s, p, "file.open", r)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (s, path);
        Err(EngineError::Other("use file.openBytes on the web".into()))
    }
}

/// A document file read and parsed by [`read_document`], which needs no session and may run on
/// any thread. `file.open` reads its file this way and then opens what it read; one read ahead
/// of time is handed to it with [`Session::stage_open`].
#[cfg(not(target_arch = "wasm32"))]
pub struct ReadDocument {
    path: String,
    disk_version: crate::disk_version::DiskVersion,
    content: ReadContent,
}

#[cfg(not(target_arch = "wasm32"))]
enum ReadContent {
    /// A DesignCraft document (or one with an InDesign extension), its repair warnings, and the
    /// links found for the background check.
    Native { doc: Box<Document>, warnings: Vec<String>, links: crate::cmd::native_links::Opened },
    /// An IDML or InDesign file's bytes, imported when installed.
    Interchange(Vec<u8>),
    /// A zipped package's bytes: its document, with the fonts of the Document Fonts folder beside
    /// it, opened when installed.
    ZippedPackage(Vec<u8>),
}

#[cfg(not(target_arch = "wasm32"))]
impl ReadDocument {
    /// The file the document was read from.
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// Read and parse the document file at `path` for `file.open`: the slow part of
/// `file.open` (reading, unzipping and decoding the document, finding its linked files). The
/// file roots in force on the calling thread apply. When `cancel` is set between steps it stops
/// with an error.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_document(path: &str, cancel: &std::sync::atomic::AtomicBool) -> Result<ReadDocument> {
    let cancelled = || cancel.load(std::sync::atomic::Ordering::Relaxed).then(|| EngineError::Other(format!("{path}: opening cancelled")));
    let bytes = crate::io::read_file(path).map_err(EngineError::Other)?;
    if let Some(e) = cancelled() {
        return Err(e);
    }
    // The content decides first: a file's extension may be missing or wrong. The extension
    // then routes files whose content isn't recognised to the reader that explains why.
    let disk_version = crate::disk_version::DiskVersion::read(path, &bytes)?;
    if super::package::is_zipped_package(&bytes) {
        return Ok(ReadDocument { path: path.to_string(), disk_version, content: ReadContent::ZippedPackage(bytes) });
    }
    let format = craft_file_formats::detect(path, &bytes);
    let native =
        matches!(craft_file_formats::detect("", &bytes), Some(craft_file_formats::Format::DesignCraft | craft_file_formats::Format::DesignCraftJson));
    let legacy = (format == Some(craft_file_formats::Format::Indd) && !native).then(|| load_bytes(&bytes).ok()).flatten();
    if format == Some(craft_file_formats::Format::Idml) || (!native && format == Some(craft_file_formats::Format::Indd) && legacy.is_none()) {
        return Ok(ReadDocument { path: path.to_string(), disk_version, content: ReadContent::Interchange(bytes) });
    }
    if !native && legacy.is_none() {
        return Err(bad("file.open", format!("{path}: not a DesignCraft or IDML file")));
    }
    let (mut d, warnings) = match legacy {
        Some(loaded) => loaded,
        None => load_bytes(&bytes)?,
    };
    drop(bytes);
    if let Some(e) = cancelled() {
        return Err(e);
    }
    let file = std::path::Path::new(path);
    if let Some(title) = file.file_name().map(|n| without_native_extension(&n.to_string_lossy()).to_string()).filter(|t| !t.is_empty()) {
        d.title = title;
    }
    crate::cmd::interchange::resolve_packaged_links(&mut d, Some(file));
    crate::cmd::datamerge::resolve_sources_on_open(&mut d, Some(file));
    let links = crate::cmd::native_links::resolve(&mut d, Some(file), true);
    Ok(ReadDocument { path: path.to_string(), disk_version, content: ReadContent::Native { doc: Box::new(d), warnings, links } })
}

/// Open the document [`read_document`] read as the active document, with its fonts and the
/// background check of its linked files, and move its file to the front of File › Open Recent.
/// → what `file.open` answers.
#[cfg(not(target_arch = "wasm32"))]
fn install_document(s: &mut Session, read: ReadDocument) -> Result<Value> {
    let ReadDocument { path, disk_version, content } = read;
    let mut r = match content {
        ReadContent::Interchange(bytes) => crate::cmd::interchange::open_idml_file(s, bytes, &path)?,
        ReadContent::ZippedPackage(bytes) => super::package::open_zipped_package(s, &bytes)?,
        ReadContent::Native { doc, mut warnings, links } => {
            let mut d = *doc;
            let (fonts, faces, font_warnings) = load_document_fonts(&mut d, &path);
            warnings.extend(font_warnings);
            warnings.extend(crate::cmd::style::grep_style_warnings(&d));
            let mut st = DocState::new(d, Some(path.clone()));
            st.fonts = fonts;
            let checks = crate::cmd::native_links::start(&mut st, links);
            let i = s.add_document(st);
            json!({"index": i, "documentFonts": faces, "warnings": warnings, "linkChecks": checks})
        }
    };
    // An imported IDML may have no automatic save destination, but Save As/Copy back to its
    // source still needs the version read before import (including a staged worker result).
    s.doc_mut()?.disk_version = Some(disk_version);
    s.prefs.note_recent_file(&path);
    // Words the document and the user dictionaries hyphenate differently: a window asks which
    // list should compose the document.
    if let Some(o) = r.as_object_mut() {
        o.insert("wordListConflicts".into(), json!(crate::cmd::spelling::word_list_conflicts(&s.doc()?.doc)));
    }
    Ok(r)
}

/// Load the fonts in the `Document Fonts` folder beside the document file at `path` for `d` alone
/// (`d.font_scope`) → (the scope, for the document's state to hold; faces; a warning for each
/// font file skipped). Nothing on the web (no folders).
pub(crate) fn load_document_fonts(d: &mut Document, path: &str) -> (Option<Arc<crate::FontScope>>, usize, Vec<String>) {
    let loaded = document_fonts(path);
    d.font_scope = loaded.0.as_ref().map_or(0, |scope| scope.0);
    loaded
}

/// [`load_document_fonts`] before there is a document to give them to: an import that reads the
/// package's fonts (a bullet stored as a glyph of one) looks them up in the scope.
pub(crate) fn document_fonts(path: &str) -> (Option<Arc<crate::FontScope>>, usize, Vec<String>) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use designcraft_fonts::DOCUMENT_FONTS_FOLDER;
        let Some(folder) = std::path::Path::new(path).parent().map(document_fonts_folder) else { return (None, 0, Vec::new()) };
        // A document's folder is the agent's to name (a recovery entry or a book lists paths too):
        // the fonts crate asks the automation roots about the folder and each font file, so fonts
        // outside the read root stay unloaded.
        let r = designcraft_fonts::FontDb::global().load_document_fonts(&folder, &|p| crate::file_access::check_read(p));
        let scope = (r.scope != 0).then(|| Arc::new(crate::FontScope(r.scope)));
        (scope, r.faces, r.skipped.into_iter().map(|s| format!("{DOCUMENT_FONTS_FOLDER}: {s}")).collect())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        (None, 0, Vec::new())
    }
}

/// The `Document Fonts` folder in `dir`, matched without regard to case: packages name it
/// `Document fonts`, and file systems on Linux are case-sensitive. The exact name wins.
#[cfg(not(target_arch = "wasm32"))]
fn document_fonts_folder(dir: &std::path::Path) -> std::path::PathBuf {
    use designcraft_fonts::DOCUMENT_FONTS_FOLDER;
    // A bare file name has an empty parent; directory traversal needs an explicit `.`.
    let dir = if dir.as_os_str().is_empty() { std::path::Path::new(".") } else { dir };
    let exact = dir.join(DOCUMENT_FONTS_FOLDER);
    if crate::io::is_dir(&exact) {
        return exact;
    }
    crate::io::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .find(|e| e.file_name().to_str().is_some_and(|n| n.eq_ignore_ascii_case(DOCUMENT_FONTS_FOLDER)) && crate::io::is_dir(e.path()))
        .map_or(exact, |e| e.path())
}

pub(super) fn file_open_bytes(s: &mut Session, p: &Value) -> Result<Value> {
    let b = base64_decode(str_param(p, "base64").unwrap_or(""));
    // Refused before anything opens.
    profile_choices(p, "file.openBytes", true)?;
    let r = open_bytes(s, str_param(p, "name"), &b, Some(p), true)?;
    open_profiles(s, p, "file.openBytes", r)
}

/// Open the document `bytes` (named `name`) taken out of a package. It isn't looked at as a
/// package again: a package inside a package would open the next, without end.
pub(super) fn open_document_bytes(s: &mut Session, name: &str, bytes: &[u8]) -> Result<Value> {
    open_bytes(s, Some(name), bytes, None, false)
}

/// Open `b`, named `name`: an IDML or InDesign file, a zipped package (only when `packages`), or
/// a DesignCraft document. `params` are the `file.openBytes` parameters the bytes came in, handed
/// on to an IDML open as they are (without them, the bytes are encoded for it).
fn open_bytes(s: &mut Session, title: Option<&str>, b: &[u8], params: Option<&Value>, packages: bool) -> Result<Value> {
    let name = title.unwrap_or_default();
    // IDML packages are recognised by their stored `mimetype` first entry, INDD files by their
    // signature (or their name).
    let format = craft_file_formats::detect(name, b);
    let native =
        matches!(craft_file_formats::detect("", b), Some(craft_file_formats::Format::DesignCraft | craft_file_formats::Format::DesignCraftJson));
    let legacy = (format == Some(craft_file_formats::Format::Indd) && !native).then(|| load_bytes(b).ok()).flatten();
    if format == Some(craft_file_formats::Format::Idml) || (!native && format == Some(craft_file_formats::Format::Indd) && legacy.is_none()) {
        return match params {
            Some(p) => crate::cmd::interchange::open_idml(s, p),
            None => crate::cmd::interchange::open_idml(s, &json!({"name": name, "base64": super::bytes::base64_encode(b)})),
        };
    }
    // A zip of a package folder: its document, with the fonts of the Document Fonts folder beside it.
    if packages && super::package::is_zipped_package(b) {
        return super::package::open_zipped_package(s, b);
    }
    let (mut d, warnings) = match legacy {
        Some(loaded) => loaded,
        None => load_bytes(b)?,
    };
    crate::cmd::datamerge::resolve_sources_on_open(&mut d, None);
    // No file to resolve relative links against, and nothing moved to links.
    let links = crate::cmd::native_links::resolve(&mut d, None, false);
    if let Some(n) = title {
        // Titled as an IDML file opened from bytes is: without its extension.
        d.title = without_native_extension(n).to_string();
    }
    let mut st = DocState::new(d, None);
    let checks = crate::cmd::native_links::start(&mut st, links);
    let i = s.add_document(st);
    Ok(json!({"index": i, "warnings": warnings, "linkChecks": checks}))
}

/// How a document's profile of one colour model stands against the working space as it opens.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TagCase {
    Untagged,
    /// Tagged with the working space (the same built-in, a name it stands in for, or the same
    /// ICC bytes).
    Working,
    Other,
    /// Tagged with a name no profile of the model has: the working space stands in, and the
    /// document keeps the name (reported as missing, never as a mismatch).
    Unresolved,
}

/// The colour policies on open, applied to the document just opened (the active one) and added
/// to `r`, what the open command answers: `colorProfiles` (per model the document's tag, the
/// working space and what was done), `profileQuestions` when `askProfiles` asks instead of
/// applying a policy, and a `warnings` line for each change. A model asked about is left as
/// stored; `profiles` overrides both the policy and the question. Changes are part of the open:
/// no undo step, and the document is modified only when a tag or colour changed.
pub(crate) fn open_profiles(s: &mut Session, p: &Value, command: &str, mut r: Value) -> Result<Value> {
    let choices = profile_choices(p, command, true)?;
    let ask = crate::cmd::bool_or(p, "askProfiles", false);
    let working = cms::working();
    let old = s.doc()?.doc.color_profiles.clone();
    let mut tags = [old.rgb.clone(), old.cmyk.clone()];
    let mut convert = Models::default();
    let mut report = serde_json::Map::new();
    let mut questions = Vec::new();
    let mut lines = Vec::new();
    for (i, (kind, id, label)) in [(ProfileKind::Rgb, "rgb", "RGB"), (ProfileKind::Cmyk, "cmyk", "CMYK")].into_iter().enumerate() {
        let (working_name, policy) = if kind == ProfileKind::Rgb { (&working.rgb, working.rgb_policy) } else { (&working.cmyk, working.cmyk_policy) };
        let document = tags[i].as_ref().map(|t| t.name.clone());
        let case = match &document {
            None => TagCase::Untagged,
            Some(name) => match cms::same_profile(kind, name, working_name) {
                Some(true) => TagCase::Working,
                Some(false) => TagCase::Other,
                None => TagCase::Unresolved,
            },
        };
        let question = |what: &str| json!({"model": id, "kind": what, "document": document, "working": working_name});
        // With colour management off, documents' profiles are ignored: nothing to compare.
        let action = match (case, choices[i]) {
            _ if !working.enabled => "none",
            // Discarding untags even a matching profile: the document then follows the working space.
            (TagCase::Working, Some(ProfileChoice::Discard)) => {
                tags[i] = None;
                lines.push(format!(
                    "{label}: discarded the document's profile {}; the working space {working_name} applies",
                    document.as_deref().unwrap_or_default()
                ));
                "dropped"
            }
            (TagCase::Working, _) => "none",
            (TagCase::Unresolved, Some(ProfileChoice::Discard)) => {
                tags[i] = None;
                "dropped"
            }
            (TagCase::Unresolved, _) => "missing",
            // Nothing to convert from: an untagged document stays untagged.
            (TagCase::Untagged, Some(_)) => "none",
            (TagCase::Untagged, None) => {
                if ask && working.ask_open_missing {
                    questions.push(question("missing"));
                }
                "none"
            }
            (TagCase::Other, choice) => {
                let choice = match choice {
                    Some(c) => Some(c),
                    None if ask && working.ask_open_mismatch => {
                        questions.push(question("mismatch"));
                        None
                    }
                    None => Some(match policy {
                        Policy::PreserveEmbedded => ProfileChoice::Keep,
                        Policy::Convert => ProfileChoice::Convert,
                        Policy::Off | Policy::PreserveNumbers => ProfileChoice::Discard,
                    }),
                };
                let from = document.as_deref().unwrap_or_default();
                match choice {
                    None => "none",
                    Some(ProfileChoice::Keep) => "kept",
                    Some(ProfileChoice::Discard) => {
                        tags[i] = None;
                        lines.push(format!("{label}: discarded the document's profile {from}; the working space {working_name} applies"));
                        "dropped"
                    }
                    Some(ProfileChoice::Convert) => {
                        // The tag itself is made below, where the document can keep the profile's bytes.
                        tags[i] = Some(DocProfile { name: working_name.clone(), asset: None });
                        if kind == ProfileKind::Rgb {
                            convert.rgb = true;
                        } else {
                            convert.cmyk = true;
                        }
                        lines.push(format!("{label}: converted from {from} to {working_name}"));
                        "converted"
                    }
                }
            }
        };
        report.insert(id.into(), json!({"document": document, "working": working_name, "action": action}));
    }
    let [rgb, cmyk] = tags;
    if rgb != old.rgb || cmyk != old.cmyk {
        let from = cms::for_document(&old);
        let st = s.doc_mut()?;
        let doc = Arc::make_mut(&mut st.doc);
        let mut tag = |t: Option<DocProfile>, converted: bool| t.map(|t| if converted { working_tag(doc, &t.name) } else { t });
        let (rgb, cmyk) = (tag(rgb, convert.rgb), tag(cmyk, convert.cmyk));
        doc.color_profiles.rgb = rgb;
        doc.color_profiles.cmyk = cmyk;
        if convert != Models::default() {
            let to = cms::for_document(&doc.color_profiles);
            convert_document_colors(doc, &from, &to, convert);
        }
        st.bump_revision();
    }
    if let Some(o) = r.as_object_mut() {
        o.insert("colorProfiles".into(), Value::Object(report));
        if !questions.is_empty() {
            o.insert("profileQuestions".into(), Value::Array(questions));
        }
        if !lines.is_empty() {
            let warnings = o.entry("warnings").or_insert_with(|| json!([]));
            if let Some(w) = warnings.as_array_mut() {
                w.extend(lines.into_iter().map(Value::String));
            }
        }
    }
    Ok(r)
}

/// A tag naming profile `name`, with the profile's ICC bytes kept in `doc` when it is a loaded one.
fn working_tag(doc: &mut Document, name: &str) -> DocProfile {
    let asset = crate::cmd::colorsettings::icc_to_embed(name).map(|bytes| {
        let id = AssetId(doc.alloc());
        doc.add_asset(Asset::icc_profile(id, name, bytes.to_vec())).0
    });
    DocProfile { name: name.to_string(), asset }
}

#[cfg(test)]
mod document_fonts_tests {
    use std::path::{Path, PathBuf};

    use designcraft_fonts::testing::font_with;
    use designcraft_fonts::{DOCUMENT_FONTS_FOLDER, FaceRef, FontDb, FontSource};
    use serde_json::{Value, json};

    use crate::Session;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dc-open-docfonts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(DOCUMENT_FONTS_FOLDER)).unwrap();
        dir
    }

    /// A new document in `s` with a text frame holding `text` set in `family`.
    fn new_document(s: &mut Session, family: &str, text: &str) {
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": text})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": text.len()})).unwrap();
        s.execute("type.char", &json!({"fontFamily": family, "fontStyle": "Regular"})).unwrap();
    }

    /// A document whose text ("Hello") is set in `family`, written to `path` (`.idml`: as IDML).
    fn write_document(path: &Path, family: &str) {
        write_document_with(path, family, "Hello");
    }

    fn write_document_with(path: &Path, family: &str, text: &str) {
        let mut s = Session::new();
        new_document(&mut s, family, text);
        if path.extension().is_some_and(|e| e == "idml") {
            std::fs::write(path, designcraft_idml::export_idml(&s.doc().unwrap().doc)).unwrap();
        } else {
            s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
        }
    }

    fn font_entry(s: &mut Session, family: &str) -> Value {
        let l = s.execute("font.list", &json!({})).unwrap();
        l.as_array().unwrap().iter().find(|f| f["family"] == family).cloned().unwrap_or_else(|| panic!("{family} in {l}"))
    }

    /// Each character of the active document's text with the face it is drawn in.
    fn glyph_faces(s: &Session) -> Vec<(char, FaceRef)> {
        let st = s.doc().unwrap();
        let mut out = Vec::new();
        for (sid, story) in &st.doc.stories {
            let cs = s.cache.get(&st.doc, *sid, None);
            for g in cs.frames.iter().flat_map(|ft| &ft.lines).flat_map(|l| &l.glyphs).filter(|g| g.visible && g.len > 0) {
                out.push((story.text[g.byte..].chars().next().unwrap(), g.face));
            }
        }
        out
    }

    fn open(s: &mut Session, path: &Path) -> Value {
        s.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap()
    }

    #[test]
    fn opening_a_document_loads_its_document_fonts() {
        const FAMILY: &str = "DocFont Open Test";
        let dir = temp_dir("designcraft");
        let fonts = dir.join(DOCUMENT_FONTS_FOLDER);
        std::fs::write(fonts.join("open.ttf"), font_with(FAMILY, &['H', 'e', 'l', 'o']).unwrap()).unwrap();
        std::fs::write(fonts.join("broken.otf"), b"not a font").unwrap();
        let path = dir.join("Brochure.designcraft");
        write_document(&path, FAMILY);
        assert!(!FontDb::global().has_family(FAMILY));

        let mut s = Session::new();
        let r = s.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(r["documentFonts"], 1, "{r}");
        assert!(r["warnings"].to_string().contains("broken.otf"), "a damaged font is reported, not fatal: {r}");
        let f = font_entry(&mut s, FAMILY);
        assert_eq!((f["missing"].clone(), f["source"].clone()), (json!(false), json!("document")), "{f}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_an_idml_file_loads_its_document_fonts() {
        const FAMILY: &str = "DocFont IDML Test";
        let dir = temp_dir("idml");
        std::fs::write(dir.join(DOCUMENT_FONTS_FOLDER).join("idml.ttf"), font_with(FAMILY, &['H']).unwrap()).unwrap();
        let path = dir.join("Brochure.idml");
        write_document(&path, FAMILY);

        let mut s = Session::new();
        let r = s.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(r["documentFonts"], 1, "{r}");
        assert_eq!(font_entry(&mut s, FAMILY)["missing"], false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_indesign_file_says_how_to_bring_it_over() {
        // The extension decides (any case), not the bytes: no InDesign-made file is needed.
        let dir = temp_dir("indd");
        let path = dir.join("Brochure.INDD");
        std::fs::write(&path, b"not a DesignCraft document").unwrap();
        let mut s = Session::new();
        let e = s.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap_err().to_string();
        assert!(e.contains("InDesign Markup (IDML)") && !e.contains("expected value"), "{e}");
        let e = s.execute("file.openBytes", &json!({"name": "Brochure.indt", "base64": ""})).unwrap_err().to_string();
        assert!(e.contains("InDesign Markup (IDML)"), "{e}");
        assert!(s.doc().is_err(), "nothing was opened");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_document_fonts_folder_is_found_whatever_its_case() {
        const FAMILY: &str = "DocFont Case Test";
        let dir = std::env::temp_dir().join(format!("dc-open-docfonts-case-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fonts = dir.join("Document fonts");
        std::fs::create_dir_all(&fonts).unwrap();
        std::fs::write(fonts.join("case.ttf"), font_with(FAMILY, &['H']).unwrap()).unwrap();
        let path = dir.join("Brochure.idml");
        write_document(&path, FAMILY);

        let mut s = Session::new();
        let r = open(&mut s, &path);
        assert_eq!(r["documentFonts"], 1, "{r}");
        assert_eq!(font_entry(&mut s, FAMILY)["missing"], false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn document_fonts_are_found_for_bare_and_explicit_paths() {
        // Only the child changes its working directory; parallel tests keep theirs.
        let dir = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "cmd::file::open::document_fonts_tests::document_font_paths_child", "--ignored", "--nocapture"])
            .env("DESIGNCRAFT_TEST_DOCUMENT_FONT_PATHS", "1")
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "child failed: {}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("test result: ok. 1 passed; 0 failed;"), "the subprocess helper must run exactly once: {stdout}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "subprocess helper, executed by document_fonts_are_found_for_bare_and_explicit_paths"]
    fn document_font_paths_child() {
        const FAMILY: &str = "DocFont Bare Path Test";
        assert!(std::env::var_os("DESIGNCRAFT_TEST_DOCUMENT_FONT_PATHS").is_some(), "run through the parent test");
        let cwd = std::env::current_dir().unwrap();
        std::fs::create_dir("nested").unwrap();
        std::fs::create_dir("other").unwrap();
        for extension in ["idml", "designcraft"] {
            let path = PathBuf::from(format!("t.{extension}"));
            write_document(&cwd.join(&path), FAMILY);
            write_document(&cwd.join("other").join(&path), FAMILY);
            assert_eq!(open(&mut Session::new(), &path)["documentFonts"], 0, "no font folder: {path:?}");
        }

        let roots = crate::file_access::AutomationRoots::new(&[cwd.as_path()], &[]).unwrap();
        for folder in ["Document fonts", DOCUMENT_FONTS_FOLDER] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(Path::new(folder).join("case.ttf"), font_with(FAMILY, &['H', 'e', 'l', 'o']).unwrap()).unwrap();
            if folder == DOCUMENT_FONTS_FOLDER {
                // Both spellings exist on case-sensitive file systems; the exact name still wins.
                assert_eq!(super::document_fonts_folder(Path::new("")), Path::new(".").join(DOCUMENT_FONTS_FOLDER));
            }
            for extension in ["idml", "designcraft"] {
                let name = format!("t.{extension}");
                for path in [PathBuf::from(&name), Path::new(".").join(&name), Path::new("nested/..").join(&name), cwd.join(&name)] {
                    let mut s = Session::new();
                    let r = crate::file_access::confine(roots.as_ref(), || open(&mut s, &path));
                    assert_eq!(r["documentFonts"], 1, "{folder}, {path:?}: {r}");
                    let f = font_entry(&mut s, FAMILY);
                    assert_eq!((f["missing"].clone(), f["source"].clone()), (json!(false), json!("document")), "{path:?}: {f}");
                }
            }
        }

        // Opening a second document without the folder must not inherit the first one's font.
        let mut s = Session::new();
        assert_eq!(open(&mut s, Path::new("t.idml"))["documentFonts"], 1);
        assert_eq!(open(&mut s, Path::new("other/t.designcraft"))["documentFonts"], 0);
        assert_eq!(font_entry(&mut s, FAMILY)["missing"], true);
        s.execute("file.activate", &json!({"index": 0})).unwrap();
        assert_eq!(font_entry(&mut s, FAMILY)["source"], "document");

        // Normalising the directory must not grant access outside the automation read root.
        let restricted = crate::file_access::AutomationRoots::new(&[Path::new("other")], &[]).unwrap();
        let mut doc = s.doc().unwrap().doc.as_ref().clone();
        let (scope, faces, _) = crate::file_access::confine(restricted.as_ref(), || super::load_document_fonts(&mut doc, "t.idml"));
        assert!(scope.is_none());
        assert_eq!(faces, 0);
        assert_eq!(doc.font_scope, 0);
    }

    #[test]
    fn a_document_without_the_folder_opens_as_before() {
        let dir = std::env::temp_dir().join(format!("dc-open-docfonts-none-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Plain.designcraft");
        write_document(&path, designcraft_fonts::DEFAULT_FAMILY);
        let r = Session::new().execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!((r["documentFonts"].clone(), r["warnings"].clone()), (json!(0), json!([])), "{r}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn document_fonts_belong_to_their_document() {
        const FAMILY: &str = "DocFont Scoped";
        let (a, b) = (temp_dir("scoped-a"), temp_dir("scoped-b"));
        std::fs::write(a.join(DOCUMENT_FONTS_FOLDER).join("scoped.ttf"), font_with(FAMILY, &['H', 'e', 'l', 'o']).unwrap()).unwrap();
        write_document(&a.join("A.designcraft"), FAMILY);
        write_document(&b.join("B.designcraft"), FAMILY);

        let mut s = Session::new();
        assert_eq!(open(&mut s, &a.join("A.designcraft"))["documentFonts"], 1);
        assert_eq!(open(&mut s, &b.join("B.designcraft"))["documentFonts"], 0);
        // B, open at the same time, doesn't have A's font.
        assert_eq!(font_entry(&mut s, FAMILY)["missing"], true);
        assert!(glyph_faces(&s).iter().all(|(_, f)| f.family != FAMILY), "{:?}", glyph_faces(&s));
        s.execute("file.activate", &json!({"index": 0})).unwrap();
        assert_eq!(font_entry(&mut s, FAMILY)["source"], "document");
        assert!(glyph_faces(&s).iter().all(|(_, f)| f.family == FAMILY), "{:?}", glyph_faces(&s));
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn each_document_sets_its_own_font_of_a_name() {
        const FAMILY: &str = "DocFont Same";
        let (a, b) = (temp_dir("same-a"), temp_dir("same-b"));
        let (a_font, b_font) = (a.join(DOCUMENT_FONTS_FOLDER).join("same.ttf"), b.join(DOCUMENT_FONTS_FOLDER).join("same.ttf"));
        // A's font has both letters, B's only `b`.
        std::fs::write(&a_font, font_with(FAMILY, &['a', 'b']).unwrap()).unwrap();
        std::fs::write(&b_font, font_with(FAMILY, &['b']).unwrap()).unwrap();
        // The same words in both: the word cache must not hand one document's shaping to the other.
        write_document_with(&a.join("A.designcraft"), FAMILY, "ab ab ab");
        write_document_with(&b.join("B.designcraft"), FAMILY, "ab ab ab");

        let mut s = Session::new();
        open(&mut s, &a.join("A.designcraft"));
        open(&mut s, &b.join("B.designcraft"));
        // Fallback fonts for the `a` B's font lacks: never A's font.
        s.execute("document.preferences", &json!({"glyphFallback": true})).unwrap();
        let in_b = glyph_faces(&s);
        s.execute("file.activate", &json!({"index": 0})).unwrap();
        let in_a = glyph_faces(&s);
        assert_eq!((in_a.len(), in_b.len()), (8, 8), "{in_a:?} {in_b:?}");
        for (c, f) in &in_a {
            assert_eq!(f.source, FontSource::Document(a_font.clone()), "`{c}` in A");
        }
        for (c, f) in &in_b {
            match c {
                'a' => assert!(f.family != FAMILY, "B's font lacks `a`, and A's isn't B's: {f:?}"),
                _ => assert_eq!(f.source, FontSource::Document(b_font.clone()), "`{c}` in B"),
            }
        }
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn closing_a_document_forgets_its_fonts_and_reopening_reuses_them() {
        const FAMILY: &str = "DocFont Closed";
        let dir = temp_dir("closed");
        std::fs::write(dir.join(DOCUMENT_FONTS_FOLDER).join("closed.ttf"), font_with(FAMILY, &['H', 'e', 'l', 'o']).unwrap()).unwrap();
        let path = dir.join("Closed.designcraft");
        write_document(&path, FAMILY);

        let mut s = Session::new();
        open(&mut s, &path);
        let first = glyph_faces(&s)[0].1;
        assert_eq!(first.family, FAMILY);
        s.execute("file.close", &json!({})).unwrap();
        // A new document can't use the closed document's font.
        new_document(&mut s, FAMILY, "Hello");
        assert_eq!(font_entry(&mut s, FAMILY)["missing"], true);
        assert!(glyph_faces(&s).iter().all(|(_, f)| f.family != FAMILY));
        // Reopened, the document has its font again: the face loaded the first time.
        assert_eq!(open(&mut s, &path)["documentFonts"], 1);
        assert!(glyph_faces(&s).iter().all(|(_, f)| *f == first), "{:?}", glyph_faces(&s));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reverted_document_keeps_its_fonts() {
        const FAMILY: &str = "DocFont Reverted";
        let dir = temp_dir("revert");
        std::fs::write(dir.join(DOCUMENT_FONTS_FOLDER).join("revert.ttf"), font_with(FAMILY, &['H', 'e', 'l', 'o']).unwrap()).unwrap();
        let path = dir.join("Revert.designcraft");
        write_document(&path, FAMILY);

        let mut s = Session::new();
        open(&mut s, &path);
        s.execute("frame.create", &json!({"rect": [72, 400, 200, 500], "content": "text", "text": "x"})).unwrap();
        s.execute("file.revert", &json!({})).unwrap();
        assert_eq!(font_entry(&mut s, FAMILY)["source"], "document");
        assert!(glyph_faces(&s).iter().all(|(_, f)| f.family == FAMILY));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bold_and_italic_link_the_document_fonts_styles() {
        const FAMILY: &str = "DocFont Linked";
        let dir = temp_dir("linked");
        std::fs::write(dir.join(DOCUMENT_FONTS_FOLDER).join("linked.ttf"), font_with(FAMILY, &['H', 'e', 'l', 'o']).unwrap()).unwrap();
        let path = dir.join("Linked.designcraft");
        write_document(&path, FAMILY);

        let mut s = Session::new();
        open(&mut s, &path);
        let sid = *s.doc().unwrap().doc.stories.keys().next().unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        // The family is the document's alone: its Regular is the style without bold or italic.
        let r = s.execute("type.bold", &json!({"on": false})).unwrap();
        assert_eq!(r["fontStyle"], "Regular", "{r}");
        let r = s.execute("type.italic", &json!({"on": false})).unwrap();
        assert_eq!(r["fontStyle"], "Regular", "{r}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod open_bytes_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn legacy_and_idml_bytes_named_as_indesign_files_open_without_conversion() {
        let mut maker = Session::new();
        maker.execute("file.new", &json!({})).unwrap();
        let idml = designcraft_idml::export_idml(&maker.doc().unwrap().doc);
        let base64 = super::super::bytes::base64_encode(&idml);
        let legacy_bytes = serde_json::to_vec(&maker.doc().unwrap().doc).unwrap();
        let legacy = super::super::bytes::base64_encode(&legacy_bytes);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let legacy_path = std::env::temp_dir().join(format!("dc-legacy-indd-{}.indd", std::process::id()));
            std::fs::write(&legacy_path, &legacy_bytes).unwrap();
            let mut by_path = Session::new();
            by_path.execute("file.open", &json!({"path": legacy_path})).unwrap();
            assert_eq!(by_path.documents().len(), 1, "legacy JSON must win over an InDesign extension");
            let _ = std::fs::remove_file(&legacy_path);
        }
        for name in ["Brochure.indd", "Brochure.INDT"] {
            let mut s = Session::new();
            s.execute("file.openBytes", &json!({"name": name, "base64": legacy})).unwrap();
            assert_eq!(s.documents().len(), 1, "legacy: {name}");
            assert_eq!(s.doc().unwrap().doc.title, name, "legacy: {name}");
        }
        for command in ["file.openBytes", "file.openIdml"] {
            for name in ["Brochure.indd", "Brochure.INDT"] {
                let mut s = Session::new();
                s.execute(command, &json!({"name": name, "base64": base64})).unwrap();
                assert_eq!(s.documents().len(), 1, "{command}: {name}");
                assert_eq!(s.doc().unwrap().doc.title, "Brochure", "{command}: {name}");
            }
        }
    }

    /// A `.designcraft` file opened from bytes under its file name (a browser or host passes the
    /// name it has) is titled without the extension, as an IDML file is, so saving it gives
    /// `Brochure.designcraft` and not `Brochure.designcraft.designcraft`.
    #[test]
    fn open_bytes_titles_a_native_document_without_its_extension() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let native = s.execute("file.serialize", &json!({})).unwrap();
        for (name, title) in [
            ("Brochure.designcraft", "Brochure"),
            ("Brochure.DesignCraft", "Brochure"),
            ("Brochure", "Brochure"),
            ("Brochure.v2", "Brochure.v2"),
            ("Brochure.indd", "Brochure.indd"),
            ("Brochure.INDT", "Brochure.INDT"),
            ("Brochure.designcraft.designcraft", "Brochure.designcraft"),
            (".designcraft", ".designcraft"),
            // Names that aren't ASCII: cutting the extension's length off the end of the last one
            // would land inside its `é`.
            ("Präsentation.designcraft", "Präsentation"),
            ("日本.DESIGNCRAFT", "日本"),
            ("é", "é"),
            ("édesigncraft", "édesigncraft"),
        ] {
            let r = s.execute("file.openBytes", &json!({"name": name, "base64": native["base64"]})).unwrap();
            let st = &s.documents()[r["index"].as_u64().unwrap() as usize];
            assert_eq!((st.doc.title.as_str(), st.title()), (title, title.to_string()), "{name}");
        }
    }
}

#[cfg(test)]
mod recent_tests {
    use serde_json::json;

    use crate::Session;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("dc-recent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn saved(s: &mut Session, path: &std::path::Path) -> String {
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
        path.to_string_lossy().to_string()
    }

    /// Opening and saving put a file at the front once; Save a Copy doesn't count.
    #[test]
    fn open_and_save_order_the_list_without_duplicates() {
        let dir = temp_dir("order");
        let mut s = Session::new();
        let a = saved(&mut s, &dir.join("a.designcraft"));
        let b = saved(&mut s, &dir.join("b.designcraft"));
        assert_eq!(s.prefs.recent_files, [b.clone(), a.clone()]);
        s.execute("file.open", &json!({"path": a})).unwrap();
        assert_eq!(s.prefs.recent_files, [a.clone(), b.clone()], "reopening moves it to the front, once");
        s.execute("file.saveACopy", &json!({"path": dir.join("copy.designcraft").to_string_lossy()})).unwrap();
        assert_eq!(s.prefs.recent_files, [a.clone(), b.clone()], "a copy isn't a recent file");
        let rows = s.execute("file.recentFiles", &json!({})).unwrap();
        assert_eq!(rows[0], json!({"path": a, "name": "a.designcraft", "exists": true}));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_recent_reopens_and_a_missing_file_is_an_error_that_keeps_it_listed() {
        let dir = temp_dir("open");
        let mut s = Session::new();
        let a = saved(&mut s, &dir.join("a.designcraft"));
        let b = saved(&mut s, &dir.join("b.designcraft"));
        let r = s.execute("file.openRecent", &json!({"index": 1})).unwrap();
        assert_eq!(s.documents()[r["index"].as_u64().unwrap() as usize].path.as_deref(), Some(a.as_str()));
        assert_eq!(s.prefs.recent_files, [a.clone(), b.clone()]);
        std::fs::remove_file(&b).unwrap();
        let e = s.execute("file.openRecent", &json!({"index": 1})).unwrap_err();
        assert!(e.to_string().contains("can't be found"), "{e}");
        assert_eq!(s.prefs.recent_files, [a.clone(), b.clone()], "a disk that isn't connected comes back");
        assert_eq!(s.execute("file.recentFiles", &json!({})).unwrap()[1]["exists"], false);
        // Hostile indices are errors, never panics.
        for index in [json!(2), json!(u64::MAX), json!(-1), json!("0"), json!(null)] {
            assert!(s.execute("file.openRecent", &json!({"index": index})).is_err(), "{index}");
        }
        s.execute("file.clearRecent", &json!({})).unwrap();
        assert!(s.prefs.recent_files.is_empty());
        assert!(s.execute("file.openRecent", &json!({"index": 0})).is_err(), "disabled when empty");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Saving puts a small picture of the first page in the file, which the start screen reads
    /// without opening the document.
    #[test]
    fn saved_files_carry_a_first_page_preview() {
        let dir = temp_dir("preview");
        let mut s = Session::new();
        let a = saved(&mut s, &dir.join("a.designcraft"));
        let p = super::recent_preview(&a).expect("a preview");
        assert_eq!(p.width.max(p.height), super::PREVIEW_PX as u32);
        assert_eq!(p.rgba.len(), (p.width * p.height * 4) as usize);
        assert!(p.rgba.as_chunks::<4>().0.iter().any(|px| px[3] == 255), "the page is drawn, not left transparent");
        let copy = dir.join("copy.designcraft");
        s.execute("file.saveACopy", &json!({"path": copy.to_string_lossy()})).unwrap();
        assert!(super::recent_preview(&copy.to_string_lossy()).is_some(), "Save a Copy has one too");
        // Files without one (saved before previews), missing files and other files have none.
        let old = dir.join("old.designcraft");
        std::fs::write(&old, super::to_bytes(&s.doc().unwrap().doc).unwrap()).unwrap();
        for path in [old, dir.join("gone.designcraft"), dir.clone()] {
            assert!(super::recent_preview(&path.to_string_lossy()).is_none(), "{path:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_list_keeps_at_most_the_preferred_count() {
        let mut s = Session::new();
        for i in 0..30 {
            s.prefs.note_recent_file(&format!("/work/{i}.designcraft"));
        }
        assert_eq!(s.prefs.recent_files.len(), 20, "default: 20");
        assert_eq!(s.prefs.recent_files[0], "/work/29.designcraft");
        s.execute("prefs.set", &json!({"recentFilesMax": 3})).unwrap();
        assert_eq!(s.prefs.recent_files, ["/work/29.designcraft", "/work/28.designcraft", "/work/27.designcraft"]);
        assert_eq!(s.execute("prefs.set", &json!({"recentFilesMax": 4_000_000_000u64})).unwrap()["recentFilesMax"], crate::MAX_RECENT_FILES);
        assert!(s.execute("prefs.set", &json!({"recentFilesMax": -1})).is_err());
        s.execute("prefs.set", &json!({"recentFilesMax": 0})).unwrap();
        s.prefs.note_recent_file("/work/new.designcraft");
        assert!(s.prefs.recent_files.is_empty(), "0 keeps no list");
    }

    /// The list is a preference: it survives the round trip through prefs.json.
    #[test]
    fn the_list_survives_a_restart() {
        let mut s = Session::new();
        s.prefs.note_recent_file("/work/a.designcraft");
        let saved = serde_json::to_vec(&s.prefs).unwrap();
        let back: crate::Prefs = serde_json::from_slice(&saved).unwrap();
        assert_eq!(back.recent_files, ["/work/a.designcraft"]);
        assert_eq!(back.recent_files_max, 20);
        let old: crate::Prefs = serde_json::from_slice(br#"{"recoveryMinutes": 2.0}"#).unwrap();
        assert!(old.recent_files.is_empty(), "older prefs.json without the list still load");
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod read_install_tests {
    use std::sync::atomic::AtomicBool;

    use serde_json::json;

    use super::read_document;
    use crate::Session;

    /// A document read on another thread and staged for `file.open` (what a background open
    /// does) gives the document, answer and recent files that `file.open` reading the file gives,
    /// without reading the file again.
    #[test]
    fn a_document_read_on_another_thread_opens_as_file_open_opens_it() {
        let dir = std::env::temp_dir().join(format!("dc-read-install-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("photo.png");
        std::fs::write(
            &image,
            crate::tests::past_auto_embed(&designcraft_render::Rendered { width: 40, height: 20, pixels: [200, 90, 30, 255].repeat(800) }.to_png()),
        )
        .unwrap();
        let path = dir.join("Brochure.designcraft").to_string_lossy().to_string();
        let mut writer = Session::new();
        writer.execute("file.new", &json!({})).unwrap();
        writer.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Hello"})).unwrap();
        writer.execute("file.place", &json!({"path": image.to_string_lossy(), "x": 40, "y": 260})).unwrap();
        writer.execute("file.save", &json!({"path": path})).unwrap();

        let mut by_command = Session::new();
        let opened = by_command.execute("file.open", &json!({"path": path})).unwrap();

        let worker_path = path.clone();
        let read = std::thread::spawn(move || read_document(&worker_path, &AtomicBool::new(false))).join().unwrap().unwrap();
        assert_eq!(read.path(), path);
        let saved = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let mut staged = Session::new();
        staged.stage_open(read);
        let installed = staged.execute("file.open", &json!({"path": path})).unwrap();

        assert_eq!(installed, opened);
        // Asset data keys are process-wide counters, so compare the saved form and the data apart.
        let (a, b) = (&staged.doc().unwrap().doc, &by_command.doc().unwrap().doc);
        assert_eq!(serde_json::to_value(a).unwrap(), serde_json::to_value(b).unwrap());
        let data = |d: &designcraft_doc::Document| d.assets.values().map(|x| (x.id, x.data.is_linked(), x.data.len())).collect::<Vec<_>>();
        assert_eq!(data(a), data(b));
        assert_eq!(staged.doc().unwrap().path, by_command.doc().unwrap().path);
        assert_eq!(staged.prefs.recent_files, by_command.prefs.recent_files);
        assert!(staged.execute("file.open", &json!({"path": path})).is_err(), "a staged document opens once");

        std::fs::write(&path, saved).unwrap();
        let cancelled = read_document(&path, &AtomicBool::new(true));
        assert!(cancelled.is_err_and(|e| e.to_string().contains("cancelled")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
