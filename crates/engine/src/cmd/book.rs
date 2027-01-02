//! Books (File › New / Open Book): an ordered list of documents with continuous page numbers,
//! styles synchronised from a style source, and one PDF for the whole book. Saved as `.dcbook`.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{CommandSpec, always, bad, cmd, ok, str_param};
#[cfg(not(target_arch = "wasm32"))]
use crate::disk_version::FileStamp;
use crate::{EngineError, Result, Session};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Book {
    #[serde(skip)]
    pub path: String,
    pub documents: Vec<String>,
    /// Index of the style source document.
    pub style_source: usize,
    /// Set by a manifest reorder, and by a live Entire Book Generate or Update (until the TOC document is saved);
    /// it invalidates numbering until successful pagination, Book TOC refresh or that save.
    pub numbering_needs_update: bool,
    /// Bounded semantic checkpoint, recomputed from current sources before Book TOC export.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toc_state: Option<Value>,
    pub sync_options: SyncOptions,
    /// Keys this build doesn't know, kept so rewriting a later build's manifest doesn't drop them.
    #[serde(flatten)]
    pub(crate) extra: serde_json::Map<String, Value>,
    /// The manifest bytes this session last read or wrote; Save Book and the commands that write the book's chapters
    /// check the file still holds them.
    #[serde(skip)]
    pub(crate) on_disk: Vec<u8>,
    /// The session's book differs from what it last read or wrote: book changes wait for Save Book. Session only.
    #[serde(skip)]
    pub modified: bool,
    /// Selected document indices: sorted, without duplicates, each below `documents.len()`. Session only.
    #[serde(skip)]
    pub selection: Vec<usize>,
    /// What the latest Preflight Book found. Session only.
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    pub(crate) preflight: Option<std::sync::Arc<preflight::BookPreflight>>,
}

/// What Synchronize copies from the style source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncOptions {
    pub paragraph_styles: bool,
    pub character_styles: bool,
    pub swatches: bool,
    /// Trap presets, the style source's own `[Default]` included. Off by default.
    pub trap_presets: bool,
    /// Categories a later build added, kept through this build's rewrite.
    #[serde(flatten)]
    pub(crate) extra: serde_json::Map<String, Value>,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self { paragraph_styles: true, character_styles: true, swatches: true, trap_presets: false, extra: serde_json::Map::new() }
    }
}

/// The refusal of Save Book, and part of [`refuse_changed_manifest`]'s, when the book file no longer holds the bytes this
/// session last read or wrote.
pub const CHANGED_ON_DISK: &str =
    "the book file changed on disk since this session read it; reopen the book, or run book.save with {\"overwrite\": true} to replace it";

/// The refusal of Save Book with `replaces` when the book file holds neither that version nor the one this session knows.
pub const CHANGED_SINCE_AGREED: &str =
    "the book file changed on disk since the version `replaces` names; read the file again, and pass its new SHA-256 as `replaces`";

/// Starts the refusals of [`refuse_changed_manifest`], which come before any chapter is written.
pub const NOT_UPDATED: &str = "no document was updated";

/// Before and after the reason in [`refuse_changed_manifest`]'s refusal of a book file it can't compare.
pub const CANNOT_CHECK: (&str, &str) =
    ("cannot check the book file for another session's changes", "; write the book to another file with book.saveAs, then run the command again");

/// Why a command that records a table of contents in the book refuses without a book file: the file, its folder or the
/// target of a link to it is missing.
pub const BOOK_MISSING: &str =
    "the book file is missing; write it again with book.save, or to another file with book.saveAs when that fails, then run the command again";

/// Whether the error `e` is a refusal over a book file another session changed.
pub fn changed_on_disk(e: &str) -> bool {
    e.contains(CHANGED_ON_DISK) || e.contains(CHANGED_SINCE_AGREED)
}

/// The refusal of a command that would drop the session's book while it has unsaved changes.
pub const UNSAVED: &str = "the book has unsaved changes; run book.save first, or pass {\"discard\": true} to close without saving";

/// A book file (.dcbook, any case), saved from the Book panel: the app's File › Open and the
/// headless `app.open` both open it as a book, so the check lives here for both to share.
pub fn is_book_file(name: &str) -> bool {
    std::path::Path::new(name).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("dcbook"))
}

fn has_book(s: &Session) -> std::result::Result<(), String> {
    if s.book.is_some() { Ok(()) } else { Err("no book open".into()) }
}

fn no_book() -> EngineError {
    bad("book", "no book open")
}

/// Refuses `command`, which replaces or drops the session's book, while that book has unsaved changes and the caller
/// didn't pass `discard`.
fn refuse_unsaved(s: &Session, command: &str, p: &Value) -> Result<()> {
    if s.book.as_ref().is_some_and(|b| b.modified) && p.get("discard").and_then(Value::as_bool) != Some(true) {
        return Err(bad(command, UNSAVED));
    }
    Ok(())
}

/// Write the manifest; the bytes written, so a later check compares against what this command wrote.
#[cfg(not(target_arch = "wasm32"))]
fn save(b: &Book) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec_pretty(b).map_err(|e| EngineError::Other(e.to_string()))?;
    crate::io::write_file(&b.path, &bytes).map_err(EngineError::Other)?;
    Ok(bytes)
}

/// The sha256 of the manifest bytes this session last read or wrote.
#[cfg(not(target_arch = "wasm32"))]
fn known_digest(b: &Book) -> Result<[u8; 32]> {
    crate::io::digest_stream(b.on_disk.as_slice()).map_err(|e| EngineError::Other(e.to_string()))
}

/// Write the manifest only while the file still holds the bytes this session last read or wrote, or the version with the
/// sha256 `agreed`, so another session's newer manifest is not overwritten. A file deleted since is written again.
/// Returns the bytes written.
#[cfg(not(target_arch = "wasm32"))]
fn save_unless_changed(b: &Book, agreed: Option<[u8; 32]>) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec_pretty(b).map_err(|e| EngineError::Other(e.to_string()))?;
    let accepted = [Some(known_digest(b)?), agreed];
    // Compared with write authority only, as a document save checks its own file: a book in the write root needs no
    // read root to be updated.
    crate::io::write_file_checked(&b.path, &bytes, || {
        for version in accepted.iter().flatten() {
            match crate::io::file_matches_for_write(&b.path, version) {
                Ok(true) => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Ok(false) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Err(if agreed.is_some() { CHANGED_SINCE_AGREED } else { CHANGED_ON_DISK }.to_string())
    })
    .map_err(EngineError::Other)?;
    Ok(bytes)
}

/// Refuse `command`, which is about to write chapters in the order and with the style source of the session's book `b`,
/// when the book file no longer holds the bytes this session last read or wrote: another session saved a book the
/// chapters would no longer fit. The session's own unsaved changes don't count, only the file is compared. A save that lands
/// after this check is not seen. Returns whether the book file is there: a missing one (deleted, or with a missing folder, a
/// file in its folder's place or a link that leads nowhere on the way) holds nobody's newer book, so Update Numbering and
/// Synchronize go on. A path the automation roots refuse can't be compared, whatever is there.
#[cfg(not(target_arch = "wasm32"))]
fn refuse_changed_manifest(b: &Book, command: &str) -> Result<bool> {
    manifest_known(b, command, crate::io::file_matches(&b.path, &known_digest(b)?))
}

/// [`refuse_changed_manifest`] for a command that records a table of contents in the book, so it needs the book file there
/// and readable. Compared with read authority only: without it no advice about the file's version would help.
#[cfg(not(target_arch = "wasm32"))]
fn require_known_manifest(b: &Book, command: &str) -> Result<()> {
    let known = known_digest(b)?;
    if manifest_known(b, command, crate::io::file_digest(&b.path).map(|digest| digest == known))? {
        return Ok(());
    }
    Err(bad(command, format!("{NOT_UPDATED}: {BOOK_MISSING}")))
}

/// Whether the book file is there, from its comparison with the version this session knows; another version, or one that
/// can't be compared, refuses `command`.
#[cfg(not(target_arch = "wasm32"))]
fn manifest_known(b: &Book, command: &str, same: std::io::Result<bool>) -> Result<bool> {
    match same {
        Ok(true) => Ok(true),
        // `NotADirectory`: a file in the place of the book's folder.
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => Ok(false),
        Ok(false) => Err(bad(command, format!("{NOT_UPDATED}: {CHANGED_ON_DISK}, then run the command again"))),
        Err(e) => Err(bad(command, format!("{NOT_UPDATED}: {} ({}: {e}){}", CANNOT_CHECK.0, b.path, CANNOT_CHECK.1))),
    }
}

/// The sha256 (hex) of the book's file as it is now, for `book.save`'s `replaces`; `None` when there is no file.
#[cfg(not(target_arch = "wasm32"))]
pub fn manifest_digest(b: &Book) -> std::result::Result<Option<String>, String> {
    match crate::io::file_digest(&b.path) {
        Ok(digest) => Ok(Some(digest.iter().map(|byte| format!("{byte:02x}")).collect())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", b.path)),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn manifest_digest(_: &Book) -> std::result::Result<Option<String>, String> {
    Err("books need a file system".into())
}

/// The version of the book file Save Book may replace.
enum Replace {
    /// The one this session last read or wrote.
    Known,
    /// That one, or the one with this sha256, which the caller agreed to replace.
    Agreed([u8; 32]),
    Any,
}

/// `book.save`'s `overwrite` and `replaces`. A `replaces` that names no version is an error, never a plain overwrite.
fn replace_param(p: &Value) -> Result<Replace> {
    let overwrite = p.get("overwrite").and_then(Value::as_bool) == Some(true);
    let Some(replaces) = p.get("replaces") else { return Ok(if overwrite { Replace::Any } else { Replace::Known }) };
    if !overwrite {
        return Err(bad("book.save", "`replaces` goes with `overwrite`: true"));
    }
    let wrong = || bad("book.save", format!("`replaces` is the SHA-256 of the book file in 64 hex digits, not {replaces}"));
    let hex = replaces.as_str().filter(|h| h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit())).ok_or_else(wrong)?;
    let mut digest = [0u8; 32];
    for (byte, pair) in digest.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *byte = std::str::from_utf8(pair).ok().and_then(|pair| u8::from_str_radix(pair, 16).ok()).ok_or_else(wrong)?;
    }
    Ok(Replace::Agreed(digest))
}

/// Save Book: write the session's book to its file, refusing a version of the file `replace` doesn't cover.
fn save_book(s: &mut Session, replace: Replace) -> Result<Value> {
    let mut b = s.book.as_ref().ok_or_else(no_book)?.clone();
    b.on_disk = match replace {
        Replace::Known => save_unless_changed(&b, None)?,
        // Refused before the comparison without read authority, so the answer doesn't tell whether a guess at the file's
        // contents was right.
        Replace::Agreed(digest) => {
            crate::file_access::check_read(&b.path).map_err(|e| bad("book.save", format!("`replaces` needs read access to the book file: {e}")))?;
            save_unless_changed(&b, Some(digest))?
        }
        Replace::Any => save(&b)?,
    };
    b.modified = false;
    let result = json!({"path": b.path, "bytes": b.on_disk.len()});
    s.book = Some(b);
    Ok(result)
}

#[cfg(target_arch = "wasm32")]
fn save(_: &Book) -> Result<Vec<u8>> {
    Err(EngineError::Other("books need a file system".into()))
}

#[cfg(target_arch = "wasm32")]
fn save_unless_changed(_: &Book, _: Option<[u8; 32]>) -> Result<Vec<u8>> {
    Err(EngineError::Other("books need a file system".into()))
}

/// A chapter's file, resolved against the book's file. A chapter on another computer (other than
/// the book's own network share) or a device is not opened ([`crate::io::document_path`]).
fn chapter(b: &Book, path: &str) -> Result<String> {
    crate::io::document_path(path, Some(std::path::Path::new(&b.path)))
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|why| EngineError::Other(format!("{path}: {why}")))
}

/// Indices of the chapters whose file is not under the book's own folder.
///
/// A book names its chapters by path, and `book.paginate` and `book.syncStyles` write numbering
/// and styles into each of them. A book that arrived from somewhere else can therefore name
/// `~/Documents/x.designcraft` and have the user's own file rewritten by opening it and running
/// an update. Both updates refuse such chapters unless the caller passes `allowOutside`
/// ([`allowed_outside`]), which is why the check runs before anything is written (#1597); books
/// whose chapters legitimately live in sibling folders, which is how InDesign books are usually
/// arranged, still update once the caller consents.
#[cfg(not(target_arch = "wasm32"))]
fn outside_indices(b: &Book) -> Vec<usize> {
    // The folder comes from the chapters' own resolution, so the two cannot disagree about what
    // a path means. `book.new` stores the path it was given, so a relative book path left the
    // folder relative while every chapter resolves absolute: `dir/Guide.dcbook` reported the
    // chapters beside the book as outside it, and a bare `Guide.dcbook` gave an empty folder that
    // every absolute path starts with, so nothing was reported at all. `std::path::absolute`
    // fixed those but keeps `..` where `craft_docpath` folds it, so a book opened as
    // `sub/../Guide.dcbook` had a folder no chapter beside it could start with (both noted in
    // review). Resolving a name inside the folder and taking its parent uses one rule for both.
    let Some(folder) = chapter(b, "-").ok().and_then(|p| std::path::Path::new(&p).parent().map(std::path::Path::to_path_buf)) else {
        return (0..b.documents.len()).collect();
    };
    let folder = real_location(&folder);
    (0..b.documents.len())
        .filter(|&i| chapter(b, &b.documents[i]).map(|resolved| !real_location(std::path::Path::new(&resolved)).starts_with(&folder)).unwrap_or(true))
        .collect()
}

/// The names (as the book stores them) of the chapters outside the book's folder.
#[cfg(all(test, not(target_arch = "wasm32")))]
fn outside_book_folder(b: &Book) -> Vec<String> {
    outside_indices(b).into_iter().map(|i| b.documents[i].clone()).collect()
}

/// Where a write to `path` lands, with links resolved: the file's own if it exists, else the
/// nearest existing folder above it, resolved, with the rest of the path joined on, else `path`
/// as written.
///
/// Names alone are not where an update writes. A chapter named `chapters/x.designcraft` inside the
/// book's folder, where `chapters` is a link to `~/Documents`, is the user's own file, and so is
/// a chapter file that is itself a link out; both read as inside by name (noted in review). The
/// book's folder is resolved the same way, since it can sit behind a link too (`/tmp` is one on
/// macOS). A chapter whose folder does not exist yet is resolved from the nearest folder that
/// does, so it is compared in the same form as the book's folder (on Windows a resolved path
/// carries a `\\?\` prefix that a path as written does not).
#[cfg(not(target_arch = "wasm32"))]
fn real_location(path: &std::path::Path) -> std::path::PathBuf {
    let mut rest = std::path::PathBuf::new();
    let mut at = Some(path);
    while let Some(p) = at {
        if let Ok(real) = crate::io::canonicalize(p) {
            return if rest.as_os_str().is_empty() { real } else { real.join(rest) };
        }
        match p.file_name() {
            Some(name) => rest = std::path::Path::new(name).join(&rest),
            None => break,
        }
        at = p.parent().filter(|d| !d.as_os_str().is_empty());
    }
    path.to_path_buf()
}

/// Paths outside the book's folder that the command may write, with links resolved.
/// Update Numbering must load each chapter to see whether its numbering or page layout
/// changes. Synchronize only reads the style source, so it leaves that chapter out.
#[cfg(not(target_arch = "wasm32"))]
fn written_outside(b: &Book, command: &str) -> Vec<String> {
    let source = (command == "book.syncStyles").then_some(b.style_source);
    outside_indices(b)
        .into_iter()
        .filter(|i| Some(*i) != source)
        .map(|i| match chapter(b, &b.documents[i]) {
            Ok(resolved) => real_location(std::path::Path::new(&resolved)).to_string_lossy().into_owned(),
            Err(_) => b.documents[i].clone(),
        })
        .collect()
}

/// Refuse an update that may rewrite chapters outside the book's folder unless the caller said
/// it may (`allowOutside`), before anything is written (#1597).
///
/// Reporting them afterwards, which is what an update did first, told the caller what had already
/// been rewritten and left nothing to ask. Refusing by default protects a script or an MCP client
/// as well as the UI, which asks with `book.outsideFolder` and passes the answer here.
#[cfg(not(target_arch = "wasm32"))]
fn allowed_outside(command: &str, outside: &[String], p: &Value) -> Result<()> {
    if outside.is_empty() || p.get("allowOutside").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    Err(bad(
        command,
        format!(
            "{} outside the book's folder may be rewritten: {}; pass {{\"allowOutside\": true}} to update {}",
            if outside.len() == 1 { "a chapter" } else { "chapters" },
            outside.join(", "),
            if outside.len() == 1 { "it" } else { "them" }
        ),
    ))
}

/// Every chapter's file ([`chapter`]), in order.
fn chapters(b: &Book) -> Result<Vec<String>> {
    b.documents.iter().map(|path| chapter(b, path)).collect()
}

/// The same canonical identity policy is used for membership, duplicate detection and open tabs.
#[cfg(not(target_arch = "wasm32"))]
fn identity(path: &str) -> Result<std::path::PathBuf> {
    crate::io::canonicalize(path).map_err(|e| EngineError::Other(format!("{path}: {e}")))
}

/// The open tab holding the file at `path`, the active one first.
#[cfg(not(target_arch = "wasm32"))]
fn open_tab(s: &Session, path: &str) -> Option<usize> {
    let target = identity(path).ok();
    let holds = |i: &usize| {
        s.documents()
            .get(*i)
            .and_then(|d| d.path.as_deref())
            .is_some_and(|open| open == path || target.as_ref().is_some_and(|t| identity(open).is_ok_and(|open| &open == t)))
    };
    s.active_index().into_iter().chain(0..s.documents().len()).find(holds)
}

/// Membership of the active document in the open Book is independent of other chapters' availability.
/// Inaccessible entries cannot establish membership; full collection still validates every entry.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn active_member(s: &Session) -> Result<usize> {
    let b = s.book.as_ref().ok_or_else(|| bad("toc", "Entire Book requires an open Book containing the active document"))?;
    if b.documents.len() > MAX_BATCH_CHAPTERS {
        return Err(bad("toc", "Entire Book supports at most 4096 chapters"));
    }
    let active = s.doc()?;
    let path = active.path.as_deref().ok_or_else(|| bad("toc", "save the active document and add it to the open Book first"))?;
    let active_identity = identity(path)?;
    let mut seen = std::collections::HashSet::new();
    let mut member = None;
    for (i, stored) in b.documents.iter().enumerate() {
        let Ok(resolved) = chapter(b, stored).and_then(|path| identity(&path)) else { continue };
        if !seen.insert(resolved.clone()) {
            return Err(bad("toc", format!("duplicate Book chapter: {stored}")));
        }
        if resolved == active_identity {
            member = Some(i);
        }
    }
    member.ok_or_else(|| bad("toc", "the active document is not a member of the currently open Book"))
}

/// Whether the open Book lists the active document, however the rest of the Book stands: a chapter listed twice, a
/// long Book or an active file that can't be resolved don't hide that it is listed.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn lists_active(s: &Session) -> bool {
    let Some(b) = s.book.as_ref() else { return false };
    let Some(path) = s.active().and_then(|st| st.path.as_deref()) else { return false };
    let active = identity(path).ok();
    b.documents.iter().filter_map(|stored| chapter(b, stored).ok()).any(|resolved| match &active {
        Some(active) => identity(&resolved).is_ok_and(|id| &id == active),
        None => resolved == path,
    })
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn lists_active(_: &Session) -> bool {
    false
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn active_member(_: &Session) -> Result<usize> {
    Err(bad("toc", "Entire Book requires a native file system"))
}

/// Complete traversal is stricter than membership: no missing/refused chapter may be skipped.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn toc_paths(s: &Session) -> Result<(Vec<String>, usize)> {
    let member = active_member(s)?;
    let b = s.book.as_ref().ok_or_else(no_book)?;
    let paths = chapters(b)?;
    for path in &paths {
        identity(path)?;
    }
    Ok((paths, member))
}

/// Read-only, bounded-memory chapter traversal. The active chapter comes from its live model;
/// other open chapters are refused, never read from potentially stale backing files.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn visit_toc(s: &Session, mut visit: impl FnMut(&str, &designcraft_doc::Document) -> Result<()>) -> Result<()> {
    let (paths, member) = toc_paths(s)?;
    let active = s.doc()?;
    // Preflight every open identity before collecting any chapter.
    for (i, path) in paths.iter().enumerate() {
        let chapter_identity = identity(path)?;
        for open in &s.docs {
            if open.uid != active.uid && open.path.as_ref().is_some_and(|p| identity(p).is_ok_and(|p| p == chapter_identity)) {
                return Err(bad("toc", format!("Book chapter {path} is open; save and close other Book chapters before using Entire Book")));
            }
        }
        if i == member && active.interaction.is_some() {
            return Err(bad("toc", "finish the active document interaction before using Entire Book"));
        }
    }
    for (i, path) in paths.iter().enumerate() {
        if i == member {
            visit(path, &active.doc)?;
        } else {
            let mut d = load(path)?;
            let (fonts, _, warnings) = super::file::load_document_fonts(&mut d, path);
            if !warnings.is_empty() {
                return Err(bad("toc", format!("cannot guarantee Book heading layout in {path}: {}", warnings.join("; "))));
            }
            visit(path, &d)?;
            drop(fonts);
        }
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn visit_toc(_: &Session, _: impl FnMut(&str, &designcraft_doc::Document) -> Result<()>) -> Result<()> {
    Err(bad("toc", "Entire Book requires a native file system"))
}

fn load(path: &str) -> Result<designcraft_doc::Document> {
    load_in(path, 0)
}

/// [`load`], an IDML chapter's glyph bullets looked up in the fonts of `font_scope` too (its
/// Document Fonts, [`super::file::document_fonts`]).
fn load_in(path: &str, font_scope: u32) -> Result<designcraft_doc::Document> {
    load_chapter(path, font_scope, super::interchange::import_idml_confined)
}

/// [`load_in`] for the PDF export, which keeps an IDML chapter's large graphics.
#[cfg(not(target_arch = "wasm32"))]
fn load_for_export(path: &str, font_scope: u32) -> Result<designcraft_doc::Document> {
    load_chapter(path, font_scope, super::interchange::import_idml_for_export)
}

/// How an IDML chapter is imported: [`super::interchange::import_idml_confined`] or its export form.
type ImportIdml = fn(&[u8], Option<&std::path::Path>, u32) -> designcraft_idml::Result<designcraft_doc::Document>;

fn load_chapter(path: &str, font_scope: u32, import_idml: ImportIdml) -> Result<designcraft_doc::Document> {
    #[cfg(not(target_arch = "wasm32"))]
    let bytes = crate::io::read_file(path).map_err(EngineError::Other)?;
    #[cfg(target_arch = "wasm32")]
    let bytes: Vec<u8> = {
        let _ = path;
        vec![]
    };
    from_loaded(path, &bytes, font_scope, import_idml)
}

/// [`load`], with the sha256 of the bytes the chapter was read from, which
/// [`ChapterBatch::stage`] takes so the commit can tell whether the file changed since.
#[cfg(not(target_arch = "wasm32"))]
fn load_hashed(path: &str) -> Result<(designcraft_doc::Document, [u8; 32])> {
    use sha2::{Digest, Sha256};
    let bytes = crate::io::read_file(path).map_err(EngineError::Other)?;
    Ok((from_loaded(path, &bytes, 0, super::interchange::import_idml_confined)?, Sha256::digest(&bytes).into()))
}

fn from_loaded(path: &str, bytes: &[u8], font_scope: u32, import_idml: ImportIdml) -> Result<designcraft_doc::Document> {
    if craft_file_formats::detect(path, bytes) == Some(craft_file_formats::Format::Idml) {
        return import_idml(bytes, Some(std::path::Path::new(path)), font_scope).map_err(|e| EngineError::Other(format!("{path}: {e}")));
    }
    super::file::from_bytes(bytes).map_err(|e| EngineError::Other(format!("{path}: {e}")))
}

#[cfg(not(target_arch = "wasm32"))]
const MAX_BATCH_CHAPTERS: usize = 4096;

/// Refuse an update of more chapters than a batch takes. The commands ask this before
/// [`written_outside`], which looks up every chapter on disk.
#[cfg(not(target_arch = "wasm32"))]
fn within_batch_limit(chapters: usize, command: &str) -> Result<()> {
    if chapters > MAX_BATCH_CHAPTERS {
        return Err(bad(command, format!("a book update supports at most {MAX_BATCH_CHAPTERS} chapters")));
    }
    Ok(())
}

/// The figure [`MAX_BOOK_CHAPTER_BYTES`] is derived from, not a limit the export is held to.
///
/// Nothing enforces this number. What is enforced is the retained-chapter budget below; this is
/// only the peak that budget is a third of. A chapter is also generated in full before it is
/// weighed, so a single chapter larger than this is built and only then refused -- the peak is
/// not bounded before generation (noted in review).
const MAX_BOOK_PDF_BYTES: usize = 512 << 20;

/// What the retained chapters may add up to: a third of [`MAX_BOOK_PDF_BYTES`], because three
/// things are live at the end of the export -- the chapters held to be merged, the merged output,
/// and the copy `merge_pdfs` makes of the chapter it is reading. The first check counted only the
/// chapters, so the export could reach three times the figure the refusal named (noted in
/// review). With no `path`, the merged output is also base64-encoded for the answer, a string
/// about 1.33 times its size, while the chapters and the merged output are still alive; that copy
/// is not in the budget.
///
/// A third assumes the merged output is no larger than its input. That holds where chapters share
/// fonts and images, and one measurement put it at 0.97 of the input -- but that was one document,
/// and chapters that share nothing have no reason to dedupe at all, so the assumption is not
/// established in general. This is a retained-chapter byte limit, not a guaranteed peak (noted in
/// review).
const MAX_BOOK_CHAPTER_BYTES: usize = MAX_BOOK_PDF_BYTES / 3;

/// The two figures have to move together: if the chapters' budget is ever raised without the peak
/// it is a third of, the export silently goes back to reaching three times what it allows, and
/// the refusal names a number the check no longer enforces.
///
/// Checked here rather than in a test: `assertions_on_constants` refuses these in a test body
/// (the gate runs clippy with `-D warnings`), and a `const` block evaluates them in every build
/// instead of only under `cargo test` (noted in review).
const _: () = {
    assert!(MAX_BOOK_CHAPTER_BYTES * 3 <= MAX_BOOK_PDF_BYTES, "three times the chapter budget is within the peak");
    assert!((MAX_BOOK_CHAPTER_BYTES + 1) * 3 > MAX_BOOK_PDF_BYTES, "and it is as much as a third allows, not less");
    assert!(MAX_BOOK_CHAPTER_BYTES / (1 << 20) == 170, "and the refusal names 170 MiB");
};

/// A batch keeps only bounded path records in memory. Chapter snapshots live in a private
/// temporary directory; only one document and serialized blob are live while staging. Each record
/// keeps the sha256 of the bytes its chapter was loaded from, so a chapter another session saved
/// in the meantime is not replaced.
#[cfg(not(target_arch = "wasm32"))]
struct ChapterBatch {
    directory: tempfile::TempDir,
    chapters: Vec<(String, tempfile::TempPath, [u8; 32])>,
    /// The canonical files staged so far: a book that lists one file twice would otherwise have its second write
    /// refused by the first one's change, after that first write.
    files: HashSet<std::path::PathBuf>,
    command: &'static str,
}

#[cfg(not(target_arch = "wasm32"))]
impl ChapterBatch {
    fn new(chapters: usize, command: &'static str) -> Result<Self> {
        within_batch_limit(chapters, command)?;
        let directory = tempfile::Builder::new()
            .prefix(".designcraft-book-")
            .tempdir()
            .map_err(|e| EngineError::Other(format!("{command}: cannot stage chapter changes: {e}")))?;
        Ok(Self { directory, chapters: Vec::with_capacity(chapters), files: HashSet::new(), command })
    }

    /// Stage `doc` to replace the chapter at `path`, whose bytes had the sha256 `loaded` when
    /// `doc` was read from them.
    fn stage(&mut self, path: &str, doc: &designcraft_doc::Document, loaded: [u8; 32]) -> Result<()> {
        use std::io::Write;

        if !self.files.insert(identity(path)?) {
            return Err(bad(self.command, format!("{path} is in the book twice; remove one before updating")));
        }

        // Propagate serialization errors; an empty fallback must never replace a chapter.
        let bytes = designcraft_format::save(doc).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        let mut file = tempfile::Builder::new()
            .prefix("chapter-")
            .tempfile_in(self.directory.path())
            .map_err(|e| EngineError::Other(format!("{path}: cannot stage changes: {e}")))?;
        file.write_all(&bytes).map_err(|e| EngineError::Other(format!("{path}: cannot stage changes: {e}")))?;
        self.chapters.push((path.to_string(), file.into_temp_path(), loaded));
        Ok(())
    }

    /// Write the staged chapters of the session's book `b`, unless its file changed ([`refuse_changed_manifest`]).
    fn commit(self, b: &Book) -> Result<()> {
        refuse_changed_manifest(b, self.command)?;
        self.commit_with(|path, staged, unchanged| crate::io::replace_checked(path, staged, unchanged))
    }

    /// Replace each chapter through `write`, which gets the chapter's path, its staged file and the
    /// check that the chapter still holds the bytes it was loaded from, for `io::replace_checked`.
    fn commit_with(
        self,
        mut write: impl FnMut(&std::path::Path, &std::path::Path, &mut dyn FnMut() -> std::result::Result<(), String>) -> std::io::Result<()>,
    ) -> Result<()> {
        use sha2::{Digest, Sha256};
        let mut completed = Vec::with_capacity(self.chapters.len());
        for (path, staged, loaded) in self.chapters {
            let mut changed = false;
            let written = write(std::path::Path::new(&path), &staged, &mut || -> std::result::Result<(), String> {
                let current = crate::io::read_file(&path)?;
                if <[u8; 32]>::from(Sha256::digest(&current)) == loaded {
                    Ok(())
                } else {
                    changed = true;
                    Err(format!("chapter {path} changed on disk"))
                }
            });
            if changed {
                return Err(EngineError::Other(format!(
                    "{}: chapter {path} changed on disk during the update; completed chapter paths: {completed:?}",
                    self.command
                )));
            }
            if let Err(e) = written {
                // Each file is atomic; the whole book is not. Keep the successful prefix visible
                // rather than pretending that an error undid earlier chapter replacements.
                return Err(EngineError::Other(format!(
                    "{}: failed to save chapter {path}: {e}; completed chapter paths: {completed:?}",
                    self.command
                )));
            }
            completed.push(path);
        }
        Ok(())
    }
}

/// Batch commands only write closed native chapters. IDML is an imported source, and an open
/// chapter's model (including unsaved edits) cannot be reconciled by a disk-only book update.
#[cfg(not(target_arch = "wasm32"))]
fn writable_chapter(s: &Session, path: &str, command: &'static str) -> Result<()> {
    use std::path::Path;

    if Path::new(path)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|ext| craft_file_formats::from_extension(ext) == Some(craft_file_formats::Format::Idml))
    {
        return Err(bad(command, format!("cannot change imported IDML chapter {path}; convert it to a native DesignCraft document first")));
    }
    let target = crate::io::canonicalize(path).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    if s.docs.iter().any(|doc| doc.path.as_ref().is_some_and(|open| crate::io::canonicalize(open).is_ok_and(|open| open == target))) {
        return Err(bad(command, format!("chapter {path} is open; close it before updating the book")));
    }
    if !crate::io::is_file(&target) {
        return Err(bad(command, format!("chapter {path} is not a regular file")));
    }
    // Check both the file and its resolved parent without truncating it. Replacement needs a
    // writable directory even when an in-place write would be permitted.
    crate::io::writable(&target).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    let parent = target.parent().ok_or_else(|| bad(command, format!("chapter {path} has no parent folder")))?;
    tempfile::Builder::new().prefix(".designcraft-book-check-").tempfile_in(parent).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
#[path = "book/toc.rs"]
mod toc;

#[cfg(not(target_arch = "wasm32"))]
#[path = "book/trap_presets.rs"]
mod trap_presets;
#[cfg(not(target_arch = "wasm32"))]
use trap_presets::conflicts as trap_conflicts;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use toc::PendingToc;

#[cfg(not(target_arch = "wasm32"))]
pub mod preflight;

#[cfg(not(target_arch = "wasm32"))]
/// Generate (`params`) or update the active document's Entire Book table of contents through
/// bounded Book stabilization; `all` also regenerates the document's other tables in each pass.
/// `consent` carries `allowOutside` for chapters outside the book's folder.
pub(super) fn active_toc(s: &mut Session, params: Option<&Value>, consent: &Value, all: bool) -> Result<Value> {
    let result = toc::active(s, params, consent, all);
    // Stabilization may have rewritten other chapters.
    forget_members(s);
    result
}

/// After the active document was saved: records Book TOC freshness it confirmed, or why that
/// failed (a warning for the save's result).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn finish_toc_save(s: &mut Session) -> Option<String> {
    toc::finish_save(s)
}

/// Forget the pending Book TOC confirmation of the document `uid`, whose saved file no longer
/// matches what was confirmed (reverted).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn discard_pending_toc(s: &mut Session, uid: u64) {
    toc::discard_pending(s, uid);
}

/// Why Entire Book TOC work waits on Update Numbering when only the TOC document's save is left.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn pending_toc_save(s: &Session) -> Option<String> {
    toc::pending_save(s)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn pending_toc_save(_: &Session) -> Option<String> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Numbering {
    next: u32,
    chapter: u32,
}
#[cfg(not(target_arch = "wasm32"))]
impl Numbering {
    pub(crate) fn new() -> Self {
        Self { next: 1, chapter: 0 }
    }
    /// Whether the chapter's pages had to be laid out again for their new numbers.
    pub(crate) fn apply(&mut self, d: &mut designcraft_doc::Document) -> Result<bool> {
        start_at(d, self.next);
        // The new numbers can change which side a page is on. A chapter whose pages are already
        // where they belong keeps its spreads (and their ids), so a second update leaves it alone.
        let repaginated = d.repaginate_if_needed();
        let pages = u32::try_from(d.page_count()).map_err(|_| bad("book.paginate", "too many pages for continuous numbering"))?;
        self.next = self.next.checked_add(pages).ok_or_else(|| bad("book.paginate", "too many pages for continuous numbering"))?;
        self.chapter = chapter_after(self.chapter, d.settings.chapter_source, d.settings.chapter_number);
        d.settings.chapter_number = self.chapter;
        Ok(repaginated)
    }
}

/// The chapter number Update Numbering gives a document whose chapter `source` and stored `number` these are, after a
/// document numbered `previous` (0 before the first).
#[cfg(not(target_arch = "wasm32"))]
fn chapter_after(previous: u32, source: designcraft_doc::ChapterSource, number: u32) -> u32 {
    match source {
        designcraft_doc::ChapterSource::Automatic => previous.saturating_add(1),
        designcraft_doc::ChapterSource::UserDefined => number.max(1),
        designcraft_doc::ChapterSource::SameAsPrevious => previous.max(1),
    }
}

fn refresh_available(s: &Session) -> std::result::Result<(), String> {
    has_book(s)?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        toc::closed(s).map_err(|e| e.to_string())
    }
    #[cfg(target_arch = "wasm32")]
    {
        Err("Book TOC refresh requires a native file system".into())
    }
}

fn refresh_toc(s: &mut Session, p: &Value) -> Result<Value> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let refreshed = toc::refresh(s, p);
        forget_members(s);
        refreshed
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (s, p);
        Err(bad("book.refreshToc", "books need a file system"))
    }
}
fn toc_freshness(s: &Session, p: &Value) -> Result<Value> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        Ok(toc::freshness(s, p.get("check").and_then(Value::as_bool) != Some(false)))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (s, p);
        Err(bad("book.tocFreshness", "books need a file system"))
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn paginate(s: &Session, p: &Value) -> Result<Value> {
    let b = s.book.as_ref().ok_or_else(no_book)?;
    within_batch_limit(b.documents.len(), "book.paginate")?;
    let outside = written_outside(b, "book.paginate");
    allowed_outside("book.paginate", &outside, p)?;
    if b.documents.is_empty() {
        // The same shape as a book with chapters, so a caller reads one field either way
        // (noted in review).
        refuse_changed_manifest(b, "book.paginate")?;
        return Ok(json!({"pages": 0, "chapters": [], "outsideFolder": []}));
    }
    let mut batch = ChapterBatch::new(b.documents.len(), "book.paginate")?;
    let mut numbering = Numbering::new();
    let mut chapters = Vec::with_capacity(b.documents.len());
    for path in &self::chapters(b)? {
        writable_chapter(s, path, "book.paginate")?;
        let (mut d, loaded) = load_hashed(path)?;
        let (sections, chapter_number) = (d.sections.clone(), d.settings.chapter_number);
        let repaginated = numbering.apply(&mut d)?;
        chapters.push(d.chapter_label());
        // Nothing to write for a chapter this update leaves as it is.
        if repaginated || d.sections != sections || d.settings.chapter_number != chapter_number {
            batch.stage(path, &d, loaded)?;
        }
    }
    batch.commit(b)?;
    Ok(json!({"pages": numbering.next.saturating_sub(1), "chapters": chapters, "outsideFolder": outside}))
}

/// `list` with only the last entry of each name, in the order of those last entries.
#[cfg(not(target_arch = "wasm32"))]
fn keep_last<T>(list: &[T], name: impl Fn(&T) -> &str) -> Vec<&T> {
    let mut seen = HashSet::new();
    let mut out: Vec<&T> = list.iter().rev().filter(|x| seen.insert(name(x))).collect();
    out.reverse();
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn sync_styles(s: &Session, p: &Value) -> Result<Value> {
    let b = s.book.as_ref().ok_or_else(no_book)?;
    within_batch_limit(b.documents.len(), "book.syncStyles")?;
    let o = &b.sync_options;
    let kinds =
        [("paragraphStyles", o.paragraph_styles), ("characterStyles", o.character_styles), ("swatches", o.swatches), ("trapPresets", o.trap_presets)];
    let categories: Vec<&str> = kinds.into_iter().filter_map(|(name, on)| on.then_some(name)).collect();
    // A manifest edited by hand can turn every kind off; rewriting every chapter unchanged would report a sync that copied nothing.
    if categories.is_empty() {
        return Err(bad("book.syncStyles", "turn on at least one kind to synchronize"));
    }
    let outside = written_outside(b, "book.syncStyles");
    allowed_outside("book.syncStyles", &outside, p)?;
    let mut batch = ChapterBatch::new(b.documents.len(), "book.syncStyles")?;
    let paths = chapters(b)?;
    let src_path = paths.get(b.style_source).ok_or_else(|| bad("book.syncStyles", "the book is empty"))?;
    // An IDML source's glyph bullets are read from its Document Fonts, as opening it reads them.
    let fonts = super::file::document_fonts(src_path).0;
    let src = load_in(src_path, fonts.as_ref().map_or(0, |scope| scope.0))?;
    let styles = src.styles.clone();
    // A kind that is turned off copies nothing, so the chapter keeps its own.
    let swatches = if o.swatches { src.swatches.clone() } else { Vec::new() };
    let mut trap = if o.trap_presets { trap_presets::source(&src) } else { Default::default() };
    drop(src);
    // A name the source defines twice keeps its last definition, at its last position.
    let paragraph = if o.paragraph_styles { keep_last(&styles.paragraph, |x| x.name.as_str()) } else { Vec::new() };
    let character = if o.character_styles { keep_last(&styles.character, |x| x.name.as_str()) } else { Vec::new() };
    let (paragraph_names, character_names): (HashSet<&str>, HashSet<&str>) =
        (paragraph.iter().map(|x| x.name.as_str()).collect(), character.iter().map(|x| x.name.as_str()).collect());
    let mut warnings = std::mem::take(&mut trap.warnings);
    if paragraph.is_empty() && character.is_empty() && swatches.is_empty() && trap.is_empty() {
        warnings.push("the style source has nothing of the kinds to synchronize, so no document changed".into());
    }
    let (mut synced, mut unchanged) = (0, 0);
    for (i, path) in paths.iter().enumerate() {
        if i == b.style_source {
            continue;
        }
        writable_chapter(s, path, "book.syncStyles")?;
        let (mut d, loaded) = load_hashed(path)?;
        let before = (d.styles.clone(), d.swatches.clone(), d.presets.clone());
        {
            // The source's styles replace the chapter's of the same names and go last, in the
            // source's order (one pass over each list, not one per style).
            let st = d.styles_mut();
            st.paragraph.retain(|x| !paragraph_names.contains(x.name.as_str()));
            st.paragraph.extend(paragraph.iter().map(|x| (*x).clone()));
            st.character.retain(|x| !character_names.contains(x.name.as_str()));
            st.character.extend(character.iter().map(|x| (*x).clone()));
        }
        // First index per name, as Document::swatch resolves colours.
        let mut at: HashMap<String, usize> = HashMap::new();
        for (i, w) in d.swatches.iter().enumerate() {
            at.entry(w.name.clone()).or_insert(i);
        }
        for sw in &swatches {
            match at.get(&sw.name).and_then(|i| d.swatches.get_mut(*i)) {
                Some(w) if !w.locked => *w = sw.clone(),
                Some(_) => {}
                None => {
                    at.insert(sw.name.clone(), d.swatches.len());
                    d.swatches.push(sw.clone());
                }
            }
        }
        warnings.extend(trap_presets::put(&mut d, &b.documents[i], &trap));
        // A document that already matches keeps its file as it is.
        if before.0 == d.styles && before.1 == d.swatches && before.2 == d.presets {
            unchanged += 1;
        } else {
            batch.stage(path, &d, loaded)?;
        }
        synced += 1;
    }
    batch.commit(b)?;
    let mut result = json!({"synced": synced, "unchanged": unchanged, "categories": categories, "outsideFolder": outside});
    if !warnings.is_empty() {
        result["warnings"] = json!(warnings);
    }
    Ok(result)
}

#[cfg(target_arch = "wasm32")]
fn paginate(_: &Session, _: &Value) -> Result<Value> {
    Err(EngineError::Other("books need a file system".into()))
}

#[cfg(target_arch = "wasm32")]
fn trap_conflicts(_: &Session) -> Result<Value> {
    Err(EngineError::Other("books need a file system".into()))
}

#[cfg(target_arch = "wasm32")]
fn sync_styles(_: &Session, _: &Value) -> Result<Value> {
    Err(EngineError::Other("books need a file system".into()))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "book/safety_tests.rs"]
mod safety_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "book/manifest_tests.rs"]
mod manifest_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "book/member_tests.rs"]
mod member_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "book/two_sessions_tests.rs"]
mod two_sessions_tests;

/// `book.exportPdf` options a merge of several chapters would silently lose.
fn refuse_unmergeable(p: &Value) -> Result<()> {
    let on = |k: &str| p.get(k).and_then(Value::as_bool) == Some(true);
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let standard = str_param(p, "standard").and_then(designcraft_pdf::Standard::parse).unwrap_or_default();
    let lost = [
        ("standard", standard != designcraft_pdf::Standard::None),
        ("tagged", on("tagged")),
        ("media", on("media")),
        ("author", given("author")),
        ("created", given("created")),
        ("view", given("view")),
        ("pageLayout", given("pageLayout")),
        ("fullScreen", on("fullScreen")),
        ("bookmarksPanel", on("bookmarksPanel")),
        ("advanceSeconds", p.get("advanceSeconds").and_then(Value::as_f64).is_some_and(|s| s > 0.0)),
    ];
    match lost.iter().find(|l| l.1) {
        Some((name, _)) => Err(bad("book.exportPdf", format!("`{name}` isn't supported when pages of several chapters are merged"))),
        None => Ok(()),
    }
}

/// A chapter that contributes to an export, with its own 1-based pages (`None`: all of them).
type Part = (usize, Option<Vec<usize>>);

/// The chapters the pages `p` asks for (all of them without `pages`) come from, given each chapter's page count.
fn export_parts(counts: &[usize], p: &Value) -> Result<Vec<Part>> {
    const ID: &str = "book.exportPdf";
    super::export::book_page_numbering(ID, p)?;
    let total = counts.iter().sum();
    Ok(match super::export::pages_param(ID, p, total)? {
        None => (0..counts.len()).map(|i| (i, None)).collect(),
        Some(pages) => {
            let mut parts: Vec<Part> = Vec::new();
            for page in pages {
                let mut local = page;
                let Some(chapter) = counts.iter().position(|n| {
                    let here = local < *n;
                    if !here {
                        local -= n;
                    }
                    here
                }) else {
                    return Err(bad(ID, format!("bad page {}", page + 1)));
                };
                match parts.last_mut() {
                    Some((last, Some(v))) if *last == chapter => v.push(local + 1),
                    Some((last, _)) if *last > chapter => return Err(bad(ID, "`pages`: chapters can't be exported out of book order")),
                    _ => parts.push((chapter, Some(vec![local + 1]))),
                }
            }
            parts
        }
    })
}

/// `parts` without the pages on hidden spreads (`hidden`: each chapter's, 0-based) and the chapters that leaves
/// nothing of, and how many pages that is. Refused when nothing is left.
#[cfg(not(target_arch = "wasm32"))]
fn visible_parts(parts: Vec<Part>, counts: &[usize], hidden: &[Vec<usize>]) -> Result<(Vec<Part>, usize)> {
    let (mut kept, mut skipped) = (Vec::with_capacity(parts.len()), 0);
    for (chapter, pages) in parts {
        let off = hidden.get(chapter).map_or(&[][..], Vec::as_slice);
        if off.is_empty() {
            kept.push((chapter, pages));
            continue;
        }
        let asked = pages.unwrap_or_else(|| (1..=counts.get(chapter).copied().unwrap_or(0)).collect());
        let shown: Vec<usize> = asked.iter().copied().filter(|page| !off.contains(&page.saturating_sub(1))).collect();
        skipped += asked.len() - shown.len();
        if !shown.is_empty() {
            kept.push((chapter, Some(shown)));
        }
    }
    if kept.is_empty() && skipped > 0 {
        return Err(bad("book.exportPdf", super::export::ONLY_HIDDEN));
    }
    Ok((kept, skipped))
}

/// Whether an export of `parts` merges the PDFs of several chapters, which keeps no standard, tags or
/// document-level options except the title ([`refuse_unmergeable`]). One chapter is exported as the chapter's own file.
fn merges(parts: &[Part]) -> bool {
    parts.len() > 1
}

/// Whether `book.exportPdf` with the pages of `p` merges several chapters, for chapters of `counts` pages. The Export
/// PDF dialog asks this as the page range is typed, so it offers what the export will accept.
pub fn export_merges(counts: &[usize], p: &Value) -> Result<bool> {
    export_parts(counts, p).map(|parts| merges(&parts))
}

/// The refusal `book.exportPdf` would give `p` for chapters of `counts` pages because it merges chapters, before any
/// chapter is read. A range that does not parse is not this check's to report: the export itself says so.
pub fn check_export_merge(counts: &[usize], p: &Value) -> Result<()> {
    if export_merges(counts, p).unwrap_or(false) { refuse_unmergeable(&super::export::book_params(p, true)?) } else { Ok(()) }
}

/// A book's PDF: the file, its pages, the warnings, and how many pages are left out on hidden spreads.
type BookPdf = (Vec<u8>, usize, Vec<String>, usize);

/// Every chapter's PDF, written with `file.exportPdf`'s options, as one file. `pages` counts
/// through the whole book. Pages from a single chapter are that chapter's PDF as it is.
///
/// A Book with an Entire Book table of contents exports its checked snapshot. Without one, each
/// chapter is read as usual; the first that turns out to hold one starts the export again from
/// the snapshot.
#[cfg(not(target_arch = "wasm32"))]
fn export_pdf(s: &Session, p: &Value) -> Result<BookPdf> {
    let snapshot = if toc::open_book_toc(s)? {
        toc::export_snapshot(s)?
    } else {
        let found = std::cell::Cell::new(false);
        let result = export_pdf_inner(s, p, true, |path, font_scope| {
            let d = load_for_export(path, font_scope)?;
            if super::toc::book_toc(&d).is_some() {
                found.set(true);
                return Err(bad("book.exportPdf", "the Book has an Entire Book table of contents"));
            }
            Ok(d)
        });
        if !found.get() {
            return result;
        }
        toc::export_snapshot(s)?
    };
    let paths = chapters(s.book.as_ref().ok_or_else(no_book)?)?;
    // The snapshot keeps its chapters' font scopes alive; its sources are not read again.
    let result = export_pdf_inner(s, p, false, |path, _| {
        let index =
            paths.iter().position(|q| q == path).ok_or_else(|| bad("book.exportPdf", format!("{path} is not in the checked Book snapshot")))?;
        Ok(snapshot.document(index)?.clone())
    })?;
    snapshot.verify(s)?;
    Ok(result)
}

/// [`export_pdf`] reading chapters with `read`, for tests.
#[cfg(all(test, not(target_arch = "wasm32")))]
fn export_pdf_with(s: &Session, p: &Value, mut read: impl FnMut(&str) -> Result<designcraft_doc::Document>) -> Result<(Vec<u8>, usize, Vec<String>)> {
    export_pdf_inner(s, p, true, |path, _| read(path)).map(|(bytes, pages, warnings, _)| (bytes, pages, warnings))
}

/// [`export_pdf_with`]; `fonts` loads each chapter's own fonts (a checked snapshot's are loaded already).
#[cfg(not(target_arch = "wasm32"))]
fn export_pdf_inner(s: &Session, p: &Value, fonts: bool, mut read: impl FnMut(&str, u32) -> Result<designcraft_doc::Document>) -> Result<BookPdf> {
    const ID: &str = "book.exportPdf";
    let b = s.book.clone().ok_or_else(no_book)?;
    // The same cap the staged updates use, which this path never applied (#1597).
    if b.documents.len() > MAX_BATCH_CHAPTERS {
        return Err(bad(ID, format!("a book export supports at most {MAX_BATCH_CHAPTERS} chapters")));
    }
    let paths = chapters(&b)?;
    // One chapter's model at a time (#2154): count its pages and drop it, read it again to export.
    let (counts, hidden): (Vec<usize>, Vec<Vec<usize>>) =
        paths.iter().map(|path| read(path, 0).map(|d| (d.page_count(), d.hidden_pages()))).collect::<Result<Vec<_>>>()?.into_iter().unzip();
    let total = counts.iter().sum();
    let (parts, skipped) = visible_parts(export_parts(&counts, p)?, &counts, &hidden)?;
    let merge = merges(&parts);
    // A preset resolves here, once it is known whether chapters merge.
    let resolved = super::export::book_params(p, merge)?;
    let p = &resolved;
    super::export::check_pdf_options(s, ID, p, total)?;
    if merge {
        refuse_unmergeable(p)?;
    }
    let mut warnings = Vec::new();
    let mut files = Vec::new();
    let mut held = 0usize;
    for (i, pages) in parts {
        let Some(path) = paths.get(i) else { continue };
        // The chapter's own fonts, for this export (skipped font files are logged); an IDML
        // chapter's glyph bullets are read from them.
        let _fonts = if fonts { super::file::document_fonts(path).0 } else { None };
        let font_scope = _fonts.as_ref().map_or(0, |scope| scope.0);
        let mut d = read(path, font_scope)?;
        if fonts {
            d.font_scope = font_scope;
        }
        let mut options = p.as_object().cloned().unwrap_or_default();
        if let Some(pages) = pages {
            options.insert("pages".into(), json!(pages));
        } else {
            options.remove("pages");
        }
        let (options, cache) = (Value::Object(options), designcraft_compose::Cache::new());
        // The chapter's own profiles resolve its colours in the export: offer their bytes first.
        for name in crate::colormgmt::register_unrecorded(&d) {
            warnings.push(format!("{path}: profile {name} isn't available; the working space is used"));
        }
        let r = super::export::pdf_report(s, &d, &cache, &options)
            .map_err(|e| EngineError::Other(format!("Book PDF preparation failed for {path}: {e}")))?;
        let unfit = super::export::content_warnings(&d, &cache, &options)?;
        warnings.extend(r.warnings.into_iter().chain(unfit).map(|w| format!("{path}: {w}")));
        // The spreads this chapter exports, each read by its first page as `pdf_report` does.
        let exported = designcraft_pdf::sheet_spreads(&d, &super::export::visible_options(&d, &options)?.0);
        if merge && exported.iter().any(|si| d.spreads.get(*si).and_then(|sp| sp.pages.first()).is_some_and(|pg| pg.transition.is_some())) {
            warnings.push(format!("{path}: page transitions are lost when chapters are merged"));
        }
        // A budget for what is held: every chapter's whole PDF is kept in memory to be merged, so a
        // long book of heavy chapters was unbounded (#1597). Checked as soon as the chapter is
        // exported; a chapter over the budget on its own is still generated once before it is
        // refused, as the exporter answers with one buffer.
        held = held.saturating_add(r.bytes.len());
        if held > MAX_BOOK_CHAPTER_BYTES {
            return Err(bad(
                ID,
                format!("the book's chapters are more than {} MiB of PDF: export them in parts", MAX_BOOK_CHAPTER_BYTES / (1 << 20)),
            ));
        }
        files.push((r.bytes, r.pages));
    }
    if !merge && let Some((bytes, pages)) = files.pop() {
        return Ok((bytes, pages, warnings, skipped));
    }
    // Every page's size from one opening of each chapter's PDF (not one per page).
    let files: Vec<(Vec<u8>, Vec<(f32, f32)>)> = files
        .into_iter()
        .map(|(bytes, _)| {
            let sizes = designcraft_render::pdf_page_sizes(&bytes).unwrap_or_default().into_iter().map(|(w, h)| (w as f32, h as f32)).collect();
            (bytes, sizes)
        })
        .collect();
    let pages = files.iter().map(|p| p.1.len()).sum();
    let bytes = designcraft_pdf::merge_pdfs(&files, str_param(p, "title")).map_err(|e| EngineError::Other(e.to_string()))?;
    Ok((bytes, pages, warnings, skipped))
}

#[cfg(target_arch = "wasm32")]
fn export_pdf(_: &Session, _: &Value) -> Result<BookPdf> {
    Err(EngineError::Other("books need a file system".into()))
}

#[cfg(test)]
#[path = "book/paginate_tests.rs"]
mod paginate_tests;

/// Make page numbering of `d` start at `n` (the first section).
#[cfg(not(target_arch = "wasm32"))]
fn start_at(d: &mut designcraft_doc::Document, n: u32) {
    if !d.sections.iter().any(|x| x.start == 0) {
        d.sections.insert(
            0,
            designcraft_doc::Section {
                start: 0,
                start_number: None,
                style: Default::default(),
                prefix: String::new(),
                marker: String::new(),
                include_prefix: false,
                layout: None,
            },
        );
    }
    if let Some(first) = d.sections.iter_mut().find(|x| x.start == 0) {
        first.start_number = Some(n.max(1));
    }
}

/// `stored`, a document path of `old`, rewritten so a book in `folder` (links resolved) names the same file: an
/// absolute path stays; a relative one is stored relative to `folder` when the file is inside it, else absolute.
#[cfg(not(target_arch = "wasm32"))]
fn moved_path(old: &Book, stored: &str, folder: Option<&std::path::Path>) -> String {
    if craft_docpath::resolve(stored, None).is_ok_and(|p| p.is_absolute()) {
        return stored.to_string();
    }
    // A path the old book can't resolve names no file to keep, so it stays as written.
    let Ok(resolved) = chapter(old, stored) else {
        return stored.to_string();
    };
    inside_folder(folder, std::path::Path::new(&resolved)).unwrap_or(resolved)
}

/// `file` relative to `folder` (links resolved) when it is inside it, joined with `/`, which resolves on every
/// platform, so the book still opens where it is copied.
#[cfg(not(target_arch = "wasm32"))]
fn inside_folder(folder: Option<&std::path::Path>, file: &std::path::Path) -> Option<String> {
    let inside = real_location(file).strip_prefix(folder?).ok()?.to_path_buf();
    Some(inside.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"))
}

/// The book's folder, links resolved, as `outside_indices` finds it.
#[cfg(not(target_arch = "wasm32"))]
fn book_folder(b: &Book) -> Option<std::path::PathBuf> {
    chapter(b, "-").ok().and_then(|f| std::path::Path::new(&f).parent().map(real_location))
}

/// How the book stores `path`, a document path as a command got it, where a relative path names a file in the
/// working folder: an absolute path as given (its real location when it has a `..`); a relative one relative to the book's folder when the file is inside
/// it, else its real location (links resolved, so a `..` after a link names the file that was checked).
#[cfg(not(target_arch = "wasm32"))]
fn stored_member(b: &Book, path: &str) -> String {
    let given = std::path::Path::new(path);
    if given.is_absolute() {
        // A `..` after a link names the file the system reached, not the one the stored name would resolve to.
        return if given.components().any(|c| c == std::path::Component::ParentDir) {
            real_location(given).to_string_lossy().into_owned()
        } else {
            path.to_string()
        };
    }
    let Ok(absolute) = std::path::absolute(path) else {
        return path.to_string();
    };
    inside_folder(book_folder(b).as_deref(), &absolute).unwrap_or_else(|| real_location(&absolute).to_string_lossy().into_owned())
}

#[cfg(not(target_arch = "wasm32"))]
fn save_as(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "book.saveAs";
    let path = str_param(p, "path").ok_or_else(|| bad(CMD, "`path` required"))?.to_string();
    if !is_book_file(&path) {
        return Err(bad(CMD, "a book file name ends in .dcbook"));
    }
    let old = s.book.as_ref().ok_or_else(no_book)?;
    // The book's own file is saved as Save Book saves it: a file another session changed is refused whatever
    // `overwrite` says, because `overwrite` only agrees to replace an existing file.
    if real_location(std::path::Path::new(&path)) == real_location(std::path::Path::new(&old.path)) {
        return save_book(s, Replace::Known);
    }
    // Asked with write authority, so a file in a write root outside every read root still counts as existing.
    if crate::io::write_target(&path).map_err(EngineError::Other)?.existed && p.get("overwrite").and_then(Value::as_bool) != Some(true) {
        return Err(bad(CMD, format!("{path} exists")));
    }
    let mut b = Book { path, ..old.clone() };
    // The new book's folder as `outside_indices` finds it, so both use one rule for what is inside.
    let folder = book_folder(&b);
    b.documents = old.documents.iter().map(|stored| moved_path(old, stored, folder.as_deref())).collect();
    // The TOC checkpoint names chapters by their stored names, so it follows them to keep naming the same files.
    let renamed: HashMap<&str, &str> =
        old.documents.iter().zip(&b.documents).filter(|(was, now)| was != now).map(|(was, now)| (was.as_str(), now.as_str())).collect();
    if !renamed.is_empty() {
        const NAMES: [(&str, &str); 2] = [("chapters", "name"), ("headings", "document")];
        // A checkpoint naming a file the book no longer lists is stale already. Renaming the rest could give a new
        // member the name it holds and make it read as fresh, so it is dropped.
        let stale = b.toc_state.as_ref().is_some_and(|state| {
            NAMES.iter().any(|(list, key)| {
                let mut names = state.get(*list).and_then(Value::as_array).into_iter().flatten().filter_map(|item| item.get(*key)?.as_str());
                names.any(|name| !old.documents.iter().any(|d| d == name))
            })
        });
        if stale {
            b.toc_state = None;
        }
        for (list, key) in NAMES {
            for item in b.toc_state.as_mut().and_then(|state| state.get_mut(list)).and_then(Value::as_array_mut).into_iter().flatten() {
                if let Some(name) = item.get_mut(key)
                    && let Some(now) = name.as_str().and_then(|n| renamed.get(n))
                {
                    *name = json!(now);
                }
            }
        }
    }
    b.on_disk = save(&b)?;
    b.modified = false;
    let result = json!({"path": b.path, "bytes": b.on_disk.len()});
    s.book = Some(b);
    // A TOC confirmation names the old book file.
    s.pending_book_toc = None;
    Ok(result)
}

#[cfg(target_arch = "wasm32")]
fn save_as(_: &mut Session, _: &Value) -> Result<Value> {
    Err(EngineError::Other("books need a file system".into()))
}

/// A zero-based index parameter value; one too large for this platform reads as `usize::MAX`, which no book has.
fn index_value(v: &Value) -> Option<usize> {
    v.as_u64().map(|i| usize::try_from(i).unwrap_or(usize::MAX))
}

/// The documents a command acts on, from its `documents` parameter: every index in book order when it is absent,
/// else the listed indices deduplicated and in book order.
pub fn targets(b: &Book, p: &Value, cmd: &str) -> Result<Vec<usize>> {
    let list = match p.get("documents") {
        None => return Ok((0..b.documents.len()).collect()),
        Some(Value::Null) => return Err(bad(cmd, "`documents` must be an array of document indices")),
        Some(Value::Array(list)) => list,
        Some(other) => return Err(bad(cmd, format!("`documents` is an array of document indices, not {other}"))),
    };
    if list.is_empty() {
        return Err(bad(cmd, "`documents` is empty; leave it out to use the whole book"));
    }
    let mut out = Vec::with_capacity(list.len());
    for v in list {
        let i = index_value(v).ok_or_else(|| bad(cmd, format!("`documents` holds {v}, not a document index")))?;
        if i >= b.documents.len() {
            return Err(bad(cmd, format!("no document {i}")));
        }
        out.push(i);
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// Where index `i` is after `book.move` takes the document at `from` to `to`.
fn moved_index(i: usize, from: usize, to: usize) -> usize {
    if i == from {
        to
    } else if from < i && i <= to {
        i - 1
    } else if to <= i && i < from {
        i + 1
    } else {
        i
    }
}

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "book.select";
    let b = s.book.as_mut().ok_or_else(no_book)?;
    let list = p.get("documents").and_then(Value::as_array).ok_or_else(|| bad(CMD, "`documents` required: an array of document indices"))?;
    let mut picked = Vec::with_capacity(list.len());
    for v in list {
        let i = index_value(v).ok_or_else(|| bad(CMD, format!("`documents` holds {v}, not a document index")))?;
        if i >= b.documents.len() {
            return Err(bad(CMD, format!("no document {i}")));
        }
        picked.push(i);
    }
    picked.sort_unstable();
    picked.dedup();
    let mut selection = b.selection.clone();
    match p.get("mode") {
        None => selection = picked,
        Some(Value::String(mode)) if mode == "replace" => selection = picked,
        Some(Value::String(mode)) if mode == "add" => selection.extend(picked),
        Some(Value::String(mode)) if mode == "toggle" => {
            for i in picked {
                match selection.binary_search(&i) {
                    Ok(at) => {
                        selection.remove(at);
                    }
                    Err(at) => selection.insert(at, i),
                }
            }
        }
        Some(other) => return Err(bad(CMD, format!("`mode` is replace, add or toggle, not {other}"))),
    }
    selection.sort_unstable();
    selection.dedup();
    b.selection = selection;
    Ok(json!({"selection": b.selection}))
}

/// What `book.list` read from a member file, kept while the file's length and modified time stay the same.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq)]
pub struct MemberInfo {
    len: u64,
    modified: Option<std::time::SystemTime>,
    pub pages: usize,
    /// The document's own number for its first page (`Document::page_number(0)`).
    pub first_number: u32,
    pub first_name: String,
    pub last_name: String,
    pub chapter_number: u32,
    pub chapter_source: designcraft_doc::ChapterSource,
}

/// A member of the open book: loaded, or why not.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq)]
pub enum MemberStatus {
    Available(MemberInfo),
    /// There is no regular file at the resolved path.
    Missing(String),
    /// The stored path can't be resolved, or the automation roots refuse it.
    Refused(String),
    /// The file exists but does not load.
    Unreadable(String),
}

#[cfg(not(target_arch = "wasm32"))]
impl MemberStatus {
    pub fn info(&self) -> Option<&MemberInfo> {
        match self {
            Self::Available(info) => Some(info),
            _ => None,
        }
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Available(_) => None,
            Self::Missing(e) | Self::Refused(e) | Self::Unreadable(e) => Some(e),
        }
    }

    fn word(&self) -> &'static str {
        match self {
            Self::Available(_) => "available",
            Self::Missing(_) => "missing",
            Self::Refused(_) => "refused",
            Self::Unreadable(_) => "unreadable",
        }
    }
}

/// What the file system says about the member file at `path` (resolved), or why there is none to load.
#[cfg(not(target_arch = "wasm32"))]
fn regular_file(path: &str) -> std::result::Result<crate::io::Metadata, MemberStatus> {
    if let Err(e) = crate::file_access::check_read(path) {
        return Err(MemberStatus::Refused(format!("{path}: {e}")));
    }
    match crate::io::metadata(path) {
        Ok(meta) if crate::io::is_file(path) => Ok(meta),
        Ok(_) => Err(MemberStatus::Missing(format!("{path} is not a file"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(MemberStatus::Missing(format!("{path}: {e}"))),
        Err(e) => Err(MemberStatus::Unreadable(format!("{path}: {e}"))),
    }
}

/// What [`probe`] finds of a member.
#[cfg(not(target_arch = "wasm32"))]
struct Probed {
    status: MemberStatus,
    /// The canonical path of the file, when there is one.
    key: Option<std::path::PathBuf>,
    /// The version of the file, looked at before it was read.
    stamp: Option<FileStamp>,
}

/// The member file at `path` (resolved), from `cache` while its length and modified time are unchanged.
#[cfg(not(target_arch = "wasm32"))]
fn probe(cache: &mut HashMap<std::path::PathBuf, MemberInfo>, path: &str) -> Probed {
    let meta = match regular_file(path) {
        Ok(meta) => meta,
        Err(status) => return Probed { status, key: None, stamp: None },
    };
    let stamp = Some(FileStamp::from(&meta));
    let key = match crate::io::canonicalize(path) {
        Ok(key) => key,
        Err(e) => return Probed { status: MemberStatus::Unreadable(format!("{path}: {e}")), key: None, stamp },
    };
    let (len, modified) = (meta.len(), meta.modified().ok());
    if let Some(info) = cache.get(&key)
        && modified.is_some()
        && info.len == len
        && info.modified == modified
    {
        return Probed { status: MemberStatus::Available(info.clone()), key: Some(key), stamp };
    }
    let status = match load(path) {
        Ok(d) => {
            let pages = d.page_count();
            let info = MemberInfo {
                len,
                modified,
                pages,
                first_number: d.page_number(0),
                first_name: d.page_name(0),
                last_name: d.page_name(pages.saturating_sub(1)),
                chapter_number: d.settings.chapter_number,
                chapter_source: d.settings.chapter_source,
            };
            // A file system without modified times can't tell a changed file, so nothing is kept for it.
            if modified.is_some() {
                cache.insert(key.clone(), info.clone());
            }
            MemberStatus::Available(info)
        }
        Err(e) => {
            cache.remove(&key);
            MemberStatus::Unreadable(e.to_string())
        }
    };
    Probed { status, key: Some(key), stamp }
}

/// The open book's document at `index`, read through the session's member cache.
#[cfg(not(target_arch = "wasm32"))]
pub fn member_status(s: &mut Session, index: usize) -> Result<MemberStatus> {
    let b = s.book.as_ref().ok_or_else(no_book)?;
    let stored = b.documents.get(index).ok_or_else(|| bad("book", format!("no document {index}")))?;
    Ok(match chapter(b, stored) {
        Ok(path) => probe(&mut s.book_members, &path).status,
        Err(e) => MemberStatus::Refused(e.to_string()),
    })
}

/// Drop what the member cache read: a chapter batch or a conversion just wrote member files.
fn forget_members(s: &mut Session) {
    #[cfg(not(target_arch = "wasm32"))]
    s.book_members.clear();
    #[cfg(target_arch = "wasm32")]
    let _ = s;
}

/// A document's name as the Book panel shows it: the stored path's file name.
#[cfg(not(target_arch = "wasm32"))]
fn member_name(stored: &str) -> &str {
    std::path::Path::new(stored).file_name().and_then(std::ffi::OsStr::to_str).unwrap_or(stored)
}

/// Refuse `command` while a document at one of `indices` is missing or refused, before any chapter is read for the
/// update; `before` ends the message ("updating numbering"). Only the file system is asked, so a member that exists but
/// doesn't load is left to the update's own read, which names it.
#[cfg(not(target_arch = "wasm32"))]
fn refuse_unavailable(s: &Session, command: &str, indices: &[usize], before: &str) -> Result<()> {
    let b = s.book.as_ref().ok_or_else(no_book)?;
    for &i in indices {
        let stored = b.documents.get(i).ok_or_else(|| bad(command, format!("no document {i}")))?;
        let present = chapter(b, stored).is_ok_and(|path| crate::io::is_file(&path));
        if !present {
            return Err(bad(command, format!("{} is missing or can't be read; replace or remove it before {before}", member_name(stored))));
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn list(s: &mut Session) -> Result<Value> {
    let rows = std::mem::take(&mut s.book_rows);
    let b = s.book.as_ref().ok_or_else(no_book)?;
    let mut probed = Vec::with_capacity(b.documents.len());
    for stored in &b.documents {
        probed.push(match chapter(b, stored) {
            Ok(file) => {
                let found = probe(&mut s.book_members, &file);
                (file, found)
            }
            Err(e) => (stored.clone(), Probed { status: MemberStatus::Refused(e.to_string()), key: None, stamp: None }),
        });
    }
    // A member whose file is gone can still be open. A refused path is not looked at: a book of nothing else
    // touches no file.
    let place = |(file, found): &(String, Probed)| match found.status {
        MemberStatus::Refused(_) => None,
        _ => found.key.clone().or_else(|| preflight::location(file)),
    };
    let places: Vec<_> = probed.iter().map(place).collect();
    let open = if places.iter().any(Option::is_some) { preflight::open_documents(s) } else { HashMap::new() };
    let (mut first, mut expected, mut blocked) = (1usize, Some(1usize), None);
    // The chapter number of the document before, as Update Numbering would give it.
    let mut chapter = Some(0u32);
    let mut docs = Vec::with_capacity(probed.len());
    let mut preflight = preflight::Standings::new(s, rows);
    for (i, ((stored, (file, Probed { status, stamp, .. })), place)) in b.documents.iter().zip(&probed).zip(&places).enumerate() {
        let window = place.as_ref().and_then(|place| open.get(place)).copied();
        let (is_open, modified) = (window.is_some(), window.is_some_and(crate::DocState::is_dirty));
        let mut row = match status.info() {
            Some(m) => {
                chapter = chapter.map(|c| chapter_after(c, m.chapter_source, m.chapter_number));
                let current = expected.and_then(|e| u32::try_from(e).ok()).is_some_and(|e| e == m.first_number) && chapter == Some(m.chapter_number);
                let row = json!({
                    "path": stored, "file": file, "status": status.word(), "pages": m.pages, "firstPage": first,
                    "firstName": m.first_name, "lastName": m.last_name, "expectedFirstPage": expected,
                    "numberingCurrent": current, "open": is_open, "modified": modified
                });
                first = first.saturating_add(m.pages);
                expected = expected.map(|e| e.saturating_add(m.pages));
                row
            }
            None => {
                blocked = blocked.or(Some(i));
                expected = None;
                chapter = None;
                json!({
                    "path": stored, "file": file, "status": status.word(), "error": status.error(), "pages": null,
                    "firstPage": null, "firstName": null, "lastName": null, "expectedFirstPage": null,
                    "numberingCurrent": false, "open": is_open, "modified": modified
                })
            }
        };
        row["preflight"] = preflight.as_mut().map_or(Value::Null, |p| p.row(file, preflight::OnDisk::probed(status, *stamp), window));
        docs.push(row);
    }
    let sync_options = serde_json::to_value(&b.sync_options).map_err(|e| EngineError::Other(e.to_string()))?;
    let result = json!({
        "path": b.path, "modified": b.modified, "styleSource": b.style_source, "numberingNeedsUpdate": b.numbering_needs_update, "documents": docs,
        "selection": b.selection, "syncOptions": sync_options, "blockedBy": blocked
    });
    let rows = preflight.map(preflight::Standings::into_rows).unwrap_or_default();
    drop(open);
    let kept: HashSet<std::path::PathBuf> = probed.into_iter().filter_map(|(_, found)| found.key).collect();
    s.book_members.retain(|key, _| kept.contains(key));
    s.book_rows = rows;
    Ok(result)
}

#[cfg(target_arch = "wasm32")]
fn list(_: &mut Session) -> Result<Value> {
    Err(EngineError::Other("books need a file system".into()))
}

/// The path `book.add` or `book.replace` stores for `path`, and whether it is a converted copy. A document is checked
/// by loading it. An interchange file (IDML, or InDesign that is not a DesignCraft document) is refused without
/// `convert_to`; with it, it is opened, saved as `convert_to` and closed through the file commands, so it imports as
/// File › Open does. The source file is never written.
#[cfg(not(target_arch = "wasm32"))]
fn member_file(s: &mut Session, command: &str, path: &str, convert_to: Option<&str>, overwrite: bool) -> Result<(String, bool)> {
    let bytes = crate::io::read_file(path).map_err(EngineError::Other)?;
    let interchange = craft_file_formats::detect(path, &bytes) == Some(craft_file_formats::Format::Idml) || super::interchange::is_indd(path, &bytes);
    if !interchange {
        from_loaded(path, &bytes, 0, super::interchange::import_idml_confined)?;
        return Ok((stored_member(s.book.as_ref().ok_or_else(no_book)?, path), false));
    }
    drop(bytes);
    let Some(convert_to) = convert_to else {
        return Err(bad(command, format!("{path} is an interchange file; pass {{\"convertTo\": \"<new>.designcraft\"}} to add a converted copy")));
    };
    // An `.idml` name would be saved as IDML again.
    let target = super::file::with_document_extension(convert_to);
    let source = identity(path)?;
    if s.docs.iter().any(|d| d.path.as_deref().is_some_and(|open| identity(open).is_ok_and(|open| open == source))) {
        return Err(bad(command, format!("close {path} first")));
    }
    // Asked with write authority, so a file in a write root outside every read root still counts as existing.
    let destination = crate::io::write_target(&target).map_err(EngineError::Other)?;
    if destination.existed {
        // A link to the source would write the converted copy over it.
        if let Ok(original) = crate::io::write_target(path)
            && (original.path == destination.path || crate::io::same_existing_write_file(&original, &destination))
        {
            return Err(bad(command, format!("{target} is the source file {path}; choose another name")));
        }
        if !overwrite {
            return Err(bad(command, format!("{target} exists")));
        }
    }
    let active = s.active().map(|d| d.uid);
    let opened = s.execute("file.open", &json!({"path": path}))?;
    let saved = s.execute("file.saveAs", &json!({"path": target}));
    // Closed whether or not the save worked, so a failed conversion leaves no document open, and the document that
    // was active before is active again.
    let closed = match opened.get("index") {
        Some(index) => s.execute("file.close", &json!({"index": index})),
        None => Err(bad(command, format!("{path}: the opened document has no index to close"))),
    };
    if let Some(i) = active.and_then(|uid| s.documents().iter().position(|d| d.uid == uid)) {
        s.set_active(i);
    }
    let saved = saved?;
    closed?;
    let written = saved.get("path").and_then(Value::as_str).map_or(target, str::to_string);
    forget_members(s);
    Ok((stored_member(s.book.as_ref().ok_or_else(no_book)?, &written), true))
}

#[cfg(not(target_arch = "wasm32"))]
fn add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "book.add";
    let paths: Vec<String> = match (str_param(p, "path"), p.get("paths")) {
        (Some(path), None) => vec![path.to_string()],
        (None, Some(Value::Array(list))) if !list.is_empty() => list
            .iter()
            .map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(CMD, format!("`paths` holds {v}, not a file path"))))
            .collect::<Result<_>>()?,
        (None, Some(_)) => return Err(bad(CMD, "`paths` is a non-empty array of file paths")),
        (Some(_), Some(_)) => return Err(bad(CMD, "pass `path` or `paths`, not both")),
        (None, None) => return Err(bad(CMD, "`path` or `paths` required")),
    };
    let convert_to = str_param(p, "convertTo");
    if convert_to.is_some() && p.get("paths").is_some() {
        return Err(bad(CMD, "`convertTo` takes a single `path`"));
    }
    let overwrite = p.get("overwrite").and_then(Value::as_bool) == Some(true);
    s.book.as_ref().ok_or_else(no_book)?;
    // Every file is checked (and an interchange file converted) before any is added.
    let mut files = Vec::with_capacity(paths.len());
    let mut converted = None;
    for path in &paths {
        let (file, was_converted) = member_file(s, CMD, path, convert_to, overwrite)?;
        if was_converted {
            converted = Some(file.clone());
        }
        files.push(file);
    }
    let mut b = s.book.as_ref().ok_or_else(no_book)?.clone();
    let n = files.len();
    let at = p.get("at").and_then(index_value).map_or(b.documents.len(), |i| i.min(b.documents.len()));
    // Keep a valid existing source attached to its chapter when inserting before it.
    let shift_source = b.style_source < b.documents.len() && at <= b.style_source;
    // The documents from `at` on start at later page numbers now.
    if at < b.documents.len() {
        b.numbering_needs_update = true;
    }
    let tail = b.documents.split_off(at);
    b.documents.extend(files);
    b.documents.extend(tail);
    if shift_source {
        b.style_source += n;
    }
    for i in &mut b.selection {
        if *i >= at {
            *i += n;
        }
    }
    b.modified = true;
    s.book = Some(b);
    let mut result = json!({"added": n});
    if let Some(file) = converted {
        result["convertedTo"] = json!(file);
    }
    Ok(result)
}

#[cfg(not(target_arch = "wasm32"))]
fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "book.replace";
    let index = p.get("index").and_then(index_value).ok_or_else(|| bad(CMD, "`index` required"))?;
    let path = str_param(p, "path").ok_or_else(|| bad(CMD, "`path` required"))?.to_string();
    let b = s.book.as_ref().ok_or_else(no_book)?;
    let stored = b.documents.get(index).ok_or_else(|| bad(CMD, format!("no document {index}")))?;
    if let (Ok(old), Ok(new)) = (chapter(b, stored).and_then(|file| identity(&file)), identity(&path))
        && old == new
    {
        return Ok(json!({"replaced": false}));
    }
    let overwrite = p.get("overwrite").and_then(Value::as_bool) == Some(true);
    let (file, converted) = member_file(s, CMD, &path, str_param(p, "convertTo"), overwrite)?;
    let mut b = s.book.as_ref().ok_or_else(no_book)?.clone();
    let slot = b.documents.get_mut(index).ok_or_else(|| bad(CMD, format!("no document {index}")))?;
    *slot = file.clone();
    // The style source and the selection stay at `index`, so they name the new document.
    b.numbering_needs_update = true;
    b.modified = true;
    s.book = Some(b);
    // A TOC confirmation made for the old document can no longer be published by saving.
    s.pending_book_toc = None;
    let mut result = json!({"replaced": true});
    if converted {
        result["convertedTo"] = json!(file);
    }
    Ok(result)
}

#[cfg(not(target_arch = "wasm32"))]
fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "book.remove";
    let mut b = s.book.as_ref().ok_or_else(no_book)?.clone();
    let removed = if p.get("documents").is_some() {
        targets(&b, p, CMD)?
    } else {
        let i = p.get("index").and_then(index_value).ok_or_else(|| bad(CMD, "`index` or `documents` required"))?;
        if i >= b.documents.len() {
            return Err(bad(CMD, format!("no document {i}")));
        }
        vec![i]
    };
    // `removed` is sorted: how many removed indices lie below `i`.
    let below = |i: usize| removed.partition_point(|&r| r < i);
    for &i in removed.iter().rev() {
        b.documents.remove(i);
    }
    b.style_source -= below(b.style_source);
    if b.style_source >= b.documents.len() {
        b.style_source = 0;
    }
    b.selection = b.selection.iter().filter(|&&i| removed.binary_search(&i).is_err()).map(|&i| i - below(i)).collect();
    b.modified = true;
    s.book = Some(b);
    Ok(json!({"removed": removed.len()}))
}

#[cfg(target_arch = "wasm32")]
fn add(_: &mut Session, _: &Value) -> Result<Value> {
    Err(EngineError::Other("books need a file system".into()))
}

#[cfg(target_arch = "wasm32")]
fn replace(_: &mut Session, _: &Value) -> Result<Value> {
    Err(EngineError::Other("books need a file system".into()))
}

#[cfg(target_arch = "wasm32")]
fn remove(_: &mut Session, _: &Value) -> Result<Value> {
    Err(EngineError::Other("books need a file system".into()))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "book.new", "New Book", ["File", "New"], None, "{path, discard?: bool} — an empty book file (.dcbook), which replaces the open book; refused while the open book has unsaved changes, unless discard drops them", always, |s, p| {
            let path = str_param(p, "path").ok_or_else(|| bad("book.new", "`path` required"))?.to_string();
            refuse_unsaved(s, "book.new", p)?;
            let mut b = Book { path, ..Default::default() };
            b.on_disk = save(&b)?;
            s.book = Some(b);
            forget_members(s);
            ok()
        }),
        cmd!(noundo "book.open", "Open Book", [], None, "{path, discard?: bool} — open a book file, which replaces the open book; refused while the open book has unsaved changes, unless discard drops them → {documents}", always, |s, p| {
            let path = str_param(p, "path").ok_or_else(|| bad("book.open", "`path` required"))?.to_string();
            refuse_unsaved(s, "book.open", p)?;
            #[cfg(not(target_arch = "wasm32"))]
            let bytes = crate::io::read_file(&path).map_err(EngineError::Other)?;
            #[cfg(target_arch = "wasm32")]
            let bytes: Vec<u8> = Vec::new();
            let mut b: Book = serde_json::from_slice(&bytes).map_err(|e| bad("book.open", format!("not a book: {e}")))?;
            b.path = path;
            b.on_disk = bytes;
            let n = b.documents.len();
            s.book = Some(b);
            forget_members(s);
            Ok(json!({"documents": n}))
        }),
        cmd!(noundo "book.openDocument", "Open Book Document", [], None,
        "{index, askProfiles?: bool, profiles?: {rgb?, cmyk?: keep|convert|discard}} — open the chapter at this zero-based Book index, resolving its path relative to the Book file; the colour profile params as file.open takes them. A chapter that is already open is switched to instead → {index}", has_book, |s, p| {
            let index = p.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok())
                .ok_or_else(|| bad("book.openDocument", "`index` required"))?;
            let b = s.book.as_ref().ok_or_else(no_book)?;
            let stored = b.documents.get(index).ok_or_else(|| bad("book.openDocument", format!("no document {index}")))?;
            let path = chapter(b, stored)?;
            // A second tab of the same file would be edited apart from the first.
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(i) = open_tab(s, &path) {
                s.set_active(i);
                return Ok(json!({"index": i}));
            }
            s.execute("file.open", &json!({"path": path, "askProfiles": p.get("askProfiles"), "profiles": p.get("profiles")}))
        }),
        cmd!(noundo "book.close", "Close Book", [], None, "{discard?: bool} — refused while the book has unsaved changes, unless discard closes it without saving them", has_book, |s, p| {
            refuse_unsaved(s, "book.close", p)?;
            s.book = None;
            forget_members(s);
            // The TOC confirmation belonged to this book.
            #[cfg(not(target_arch = "wasm32"))]
            {
                s.pending_book_toc = None;
            }
            ok()
        }),
        cmd!(noundo "book.add", "Add Document", [], None,
        "{path, at?: index, convertTo?: path, overwrite?: bool} or {paths: [path], at?: index} — insert the documents at `at` (default the end), in order; every file is checked before any is added. An interchange file (IDML, InDesign) needs convertTo with a single path: it is opened, saved there as a DesignCraft document (an existing file only with overwrite) and closed, and the copy is added; the source is never written → {added, convertedTo?}", has_book, add),
        cmd!(noundo "book.replace", "Replace Document", [], None,
        "{index, path, convertTo?: path, overwrite?: bool} — the document at this zero-based index is replaced by `path` at the same position (and stays the style source if it was), checked and converted as book.add does; the same file changes nothing → {replaced, convertedTo?}", has_book, replace),
        cmd!(query "book.select", "Select Book Documents", [], None,
        "{documents: [index], mode?: \"replace\"|\"add\"|\"toggle\"} — the Book panel's selection, kept only in this session (default replace; replace with [] clears) → {selection}", has_book, select),
        cmd!(noundo "book.move", "Move Book Document", [], None,
        "{from, to} — zero-based indices; to is the final index after removal (0..document count). Changes only the session's book (book.save writes it); then Update Numbering and TOC", has_book, |s, p| {
            let index = |key| p.get(key).and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok())
                .ok_or_else(|| bad("book.move", format!("`{key}` must be a non-negative index")));
            let from = index("from")?;
            let to = index("to")?;
            let mut b = s.book.as_ref().ok_or_else(no_book)?.clone();
            if from >= b.documents.len() || to >= b.documents.len() {
                return Err(bad("book.move", "source and destination must be existing document indices"));
            }
            if from == to {
                return Ok(json!({"moved": false, "numberingNeedsUpdate": b.numbering_needs_update}));
            }
            let document = b.documents.remove(from);
            b.documents.insert(to, document);
            b.style_source = moved_index(b.style_source, from, to);
            for i in &mut b.selection {
                *i = moved_index(*i, from, to);
            }
            b.selection.sort_unstable();
            b.numbering_needs_update = true;
            b.modified = true;
            s.book = Some(b);
            // A TOC confirmation made for the old order can no longer be published by saving.
            #[cfg(not(target_arch = "wasm32"))]
            {
                s.pending_book_toc = None;
            }
            Ok(json!({"moved": true, "numberingNeedsUpdate": true}))
        }),
        cmd!(noundo "book.remove", "Remove Document", [], None,
        "{index} or {documents: [index]} — remove the documents at these zero-based indices; the style source stays with its document, or moves to the next one when it is removed → {removed}", has_book, remove),
        cmd!(noundo "book.styleSource", "Style Source", [], None, "{index} — make the document at this zero-based index the style source", has_book, |s, p| {
            let i = p.get("index").and_then(Value::as_u64).ok_or_else(|| bad("book.styleSource", "`index` required: a zero-based document index"))?;
            let mut b = s.book.as_ref().ok_or_else(no_book)?.clone();
            let i = usize::try_from(i).ok().filter(|&i| i < b.documents.len()).ok_or_else(|| bad("book.styleSource", format!("no document {i}")))?;
            if i == b.style_source {
                return ok();
            }
            b.style_source = i;
            b.modified = true;
            s.book = Some(b);
            ok()
        }),
        cmd!(noundo "book.save", "Save Book", [], None,
        "{overwrite?: bool, replaces?: string} — write the session's book, with every book change since it was opened or last saved, to its file: recreates a deleted file; a file another session changed is replaced only with overwrite. With replaces, the SHA-256 (64 hex digits) of the file version the caller agreed to replace, overwrite replaces only that version or the one this session last read or saved (automation needs read access to the file for this) → {path, bytes}", has_book, |s, p| {
            save_book(s, replace_param(p)?)
        }),
        cmd!(noundo "book.saveAs", "Save Book As…", [], None,
        "{path, overwrite?: bool} — write the book to a new .dcbook file and keep working on that one; the old file is not touched, and stored document paths are rewritten to name the same files (an existing file needs overwrite). The book's own file is saved as book.save saves it, without overwrite → {path, bytes}", has_book, save_as),
        cmd!(noundo "book.syncOptions", "Synchronize Options", [], None,
        "{paragraphStyles?: bool, characterStyles?: bool, swatches?: bool, trapPresets?: bool (off in a new book; the window has no control for these options yet)} — the kinds book.syncStyles copies from the style source; stored in the book, at least one on (no params: the stored options) → {paragraphStyles, characterStyles, swatches, trapPresets}", has_book, |s, p| {
            let mut b = s.book.as_ref().ok_or_else(no_book)?.clone();
            let (mut given, mut changed) = (false, false);
            {
                let o = &mut b.sync_options;
                let kinds = [
                    ("paragraphStyles", &mut o.paragraph_styles),
                    ("characterStyles", &mut o.character_styles),
                    ("swatches", &mut o.swatches),
                    ("trapPresets", &mut o.trap_presets),
                ];
                for (key, on) in kinds {
                    if let Some(v) = p.get(key) {
                        let v = v.as_bool().ok_or_else(|| bad("book.syncOptions", format!("`{key}` must be true or false")))?;
                        given = true;
                        changed |= *on != v;
                        *on = v;
                    }
                }
                if given && !(o.paragraph_styles || o.character_styles || o.swatches || o.trap_presets) {
                    return Err(bad("book.syncOptions", "turn on at least one kind to synchronize"));
                }
            }
            let options = serde_json::to_value(&b.sync_options).map_err(|e| EngineError::Other(e.to_string()))?;
            if changed {
                b.modified = true;
                s.book = Some(b);
            }
            Ok(options)
        }),
        cmd!(query "book.list", "Book", [], None,
        "{} → {path, modified (book changes not yet saved with book.save), styleSource, numberingNeedsUpdate, selection, syncOptions, blockedBy: the index of the first document that is not available, or null, documents: [{path (as the book stores it), file (resolved against the book's folder; the stored path when it can't be resolved), status: available|missing|refused|unreadable, error (when not available), pages, firstPage (counted through the available documents), firstName, lastName (the document's own page names), expectedFirstPage (continuous numbering; null from the first unavailable document on), numberingCurrent, open, modified (open with unsaved changes), preflight (what the latest book.preflight found, as in book.preflightResult; null when the document was not checked)}]}; a document is read again only when its file's length or modified time changed", has_book, |s, _| list(s)),
        cmd!(noundo "book.paginate", "Update Numbering", [], None, "{allowOutside?: bool} — each document starts numbering where the previous one ended, and takes its chapter number (automatic: one more than the previous document's; same as previous; or its own start), and the Book's numberingNeedsUpdate flag is cleared in the session's book (book.save writes it; the documents are saved at once; chapters outside the book's folder only with allowOutside, see book.outsideFolder). Refused, with no document written, when another session changed the book file since this one read or saved it (see book.save) or the file can't be compared (book.saveAs writes another one) → {pages, chapters, outsideFolder}", has_book, |s, p| {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let n = s.book.as_ref().ok_or_else(no_book)?.documents.len();
                within_batch_limit(n, "book.paginate")?;
                refuse_unavailable(s, "book.paginate", &(0..n).collect::<Vec<_>>(), "updating numbering")?;
            }
            let paginated = paginate(s, p);
            forget_members(s);
            let result = paginated?;
            if let Some(b) = s.book.as_mut()
                && b.numbering_needs_update
            {
                b.numbering_needs_update = false;
                b.modified = true;
            }
            Ok(result)
        }),
        cmd!(noundo "book.syncStyles", "Synchronize Book", [], None, "{allowOutside?: bool} — the kinds book.syncOptions turns on (paragraph styles, character styles, swatches, trap presets) go from the style source into every document (by name; no page is assigned a trap preset) (chapters outside the book's folder only with allowOutside, see book.outsideFolder). Refused, with no document written, when another session changed the book file since this one read or saved it (see book.save) or the file can't be compared (book.saveAs writes another one) → {synced: how many documents were gone through, unchanged: how many of them had nothing to take (their files aren't written), categories, outsideFolder, warnings?: [text]}. A trap preset that this version can't read is neither copied nor replaced, and a warning names it", has_book, |s, p| {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let b = s.book.as_ref().ok_or_else(no_book)?;
                let (source, n) = (b.style_source, b.documents.len());
                within_batch_limit(n, "book.syncStyles")?;
                if source < n {
                    refuse_unavailable(s, "book.syncStyles", &[source], "synchronizing")?;
                }
            }
            let synced = sync_styles(s, p);
            forget_members(s);
            synced
        }),
        cmd!(query "trap.bookConflicts", "Trap Preset Conflicts", [], None,
        "{} → [{name, documents: [paths as the book stores them]}]: the trap presets that documents of the open book hold under one name with different settings, with the documents that hold them. `[Default]` counts where documents have their own settings for it. The documents are read from their files, so save them first", has_book, |s, _| trap_conflicts(s)),
        cmd!(query "book.outsideFolder", "Chapters Outside the Book's Folder", [], None, "{command?: \"book.paginate\"|\"book.syncStyles\"|\"book.refreshToc\"} — the chapters outside the book's own folder that update may rewrite, links resolved, to ask about first (default book.paginate, which may rewrite chapters when their numbering or page layout changes; book.refreshToc and an Entire Book toc.generate or toc.update may rewrite them all) → {chapters}", has_book, |s, p| {
            let b = s.book.as_ref().ok_or_else(no_book)?;
            // Only a missing `command` takes the default; one of another type is an error.
            let command = match p.get("command") {
                None => "book.paginate",
                Some(Value::String(c)) if matches!(c.as_str(), "book.paginate" | "book.syncStyles" | "book.refreshToc") => c.as_str(),
                Some(other) => return Err(bad("book.outsideFolder", format!("`command` is book.paginate, book.syncStyles or book.refreshToc, not {other}"))),
            };
            #[cfg(not(target_arch = "wasm32"))]
            within_batch_limit(b.documents.len(), "book.outsideFolder")?;
            #[cfg(not(target_arch = "wasm32"))]
            let chapters = written_outside(b, command);
            #[cfg(target_arch = "wasm32")]
            let chapters: Vec<String> = { let _ = b; Vec::new() };
            Ok(json!({"chapters": chapters}))
        }),
        cmd!(noundo "book.refreshToc", "Refresh Table of Contents", [], None,
        "{allowOutside?: bool} — close all Book documents first; stabilize one configured Entire Book TOC and Book numbering in at most four passes, then save (chapters outside the book's folder only with allowOutside, see book.outsideFolder). Refused, with no document written, when the book file is missing (book.save writes it again, or book.saveAs another one when that fails), when another session changed it since this one read or saved it (see book.save) or when it can't be compared (book.saveAs) → {story, entries, tocs: [{story, entries}], passes, fresh, pendingSave, history}", refresh_available, refresh_toc),
        cmd!(query "book.tocFreshness", "Book Table of Contents Freshness", [], None,
        "{check?: bool} → {configured, fresh, reason?}; read-only validation of saved Book TOC sources, numbering and content. configured is false with fresh false and a reason when the Book could not be checked for an Entire Book table (an unreadable chapter, or a size limit). With check false it only looks for an Entire Book table and returns {configured} without fresh when there is one", has_book, |s, p| toc_freshness(s, p)),
        cmd!(noundo "book.preflight", "Preflight Book", [], None,
        "{documents?: [index] (default the whole book), profile?: name of a built-in or user preflight profile (default the working profile), useEmbedded?: bool = false (each document with the profile it opens with; `profile` is ignored), layers?: all|visible|visibleAndPrintable, includeNonPrinting?: bool, pasteboard?: bool (default: the Preflight Options), report?: {format?: txt|pdf (default: by the extension of its path, else txt), path?} (writes what was found in each document, with the cause and the fix of each kind of issue)} — checks the documents in book order, one that is open as it is now, the others from their files; no document is opened or changed, and one that can't be checked doesn't stop the others. Refused while a preflight of the book that writes a report is running → as book.preflightResult, and with `report` also report: {path, bytes}, or {base64, fileName} without a path", has_book, |s, p| {
            #[cfg(not(target_arch = "wasm32"))]
            {
                preflight::run(s, p)
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = (s, p);
                Err(bad("book.preflight", "books need a file system"))
            }
        }),
        cmd!(query "book.preflightResult", "Preflight Book Results", [], None,
        "{} → what the latest book.preflight of this session found, as it stands now; null before the first: {checked, unknown (documents checked and not), documentsWithErrors, errors, warnings (in the documents checked; a file listed twice, under one name or two, counts once), members: [{index, path, file, status: clean (no errors)|errors|unknown, errors, warnings (null when unknown), stale (it was checked and changed since: its status is unknown), error? (why it is unknown), profile: {name, source, missing?}, profileDiffers, opensWith? (the profile it opens with, when that is another one), usedOpenDocument}], profile? (the one for every document), useEmbedded, layers, includeNonPrinting, pasteboard, running, stopped (ended before the last document), finished?: UTC time}. The results stay until the book is closed", has_book, |s, _| {
            #[cfg(not(target_arch = "wasm32"))]
            {
                preflight::result(s)
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = s;
                Err(bad("book.preflightResult", "books need a file system"))
            }
        }),
        cmd!(noundo "book.exportPdf", "Export Book to PDF…", [], None, "{preflight?: off (default)|warn|block (check the documents whose pages are exported first, each with the preflight profile it opens with: warn adds a warning that counts the errors and warnings, block writes nothing when there are errors or a document can't be checked), path?, pages?: \"1-3,5\" or [n] (counted through the book, in book order), pageNumbering?: absolute (section is refused: a book has no single set of sections), preset?: name (a built-in PDF preset, as file.exportPdf; when pages of several chapters are merged, its tagging is left out and a preset with a standard is refused unless standard is given; useDocumentSettings is refused: a book has no single document's settings), …the options of file.exportPdf (bleed, slug, marks, spreads, flatten, compressImages, title; standard, tagged, media, author, created, view, pageLayout, fullScreen, bookmarksPanel and advanceSeconds only when the pages come from one chapter)} — every document in order as one PDF; refused while numberingNeedsUpdate is set (reordered, or an Entire Book table of contents not yet saved: Update Numbering or save it first) and while the Book has an Entire Book table of contents that is out of date, see book.tocFreshness → {path, bytes, pages, warnings} (no path: {base64, …}); skippedHidden: how many pages on hidden spreads were left out, when there are any", has_book, |s, p| {
            let b = s.book.as_ref().ok_or_else(no_book)?;
            // Chapters numbered in an old order print wrong page numbers, with or without a table of contents.
            if b.numbering_needs_update {
                // An unsaved Entire Book table of contents sets the flag too, and only saving that document clears it.
                if let Some(why) = pending_toc_save(s) {
                    return Err(bad("book.exportPdf", why));
                }
                return Err(bad("book.exportPdf", "The Book's page numbering is out of date: the chapter order changed, or an Entire Book table of contents moved the chapters and was not saved. Run Update Numbering before exporting."));
            }
            #[cfg(not(target_arch = "wasm32"))]
            let preflight = preflight::export_gate(s, p)?;
            #[cfg(target_arch = "wasm32")]
            let preflight = None::<String>;
            let (bytes, pages, mut warnings, skipped) = export_pdf(s, p)?;
            warnings.extend(preflight);
            let out = match str_param(p, "path") {
                Some(path) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    crate::io::write_file(path, &bytes).map_err(EngineError::Other)?;
                    json!({"path": path, "bytes": bytes.len(), "pages": pages, "warnings": warnings})
                }
                None => json!({"base64": super::file::base64_encode(&bytes), "bytes": bytes.len(), "pages": pages, "warnings": warnings}),
            };
            Ok(super::export::with_skipped(out, skipped))
        }),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    /// A book names its chapters by path, and an update writes numbering and styles into each
    /// one, so a book from elsewhere can name a file of the user's own. An update now refuses,
    /// before writing anything, while a chapter lies outside the book's folder, unless the caller
    /// says it may; `book.outsideFolder` names them so the UI can ask first (#1597). Reporting
    /// them after the write, which is what this did first, left nothing to ask (noted in review).
    #[test]
    fn an_update_asks_before_it_rewrites_a_chapter_outside_the_books_folder() {
        let root = std::env::temp_dir().join(format!("dc-book-outside-{}", std::process::id()));
        let (inside, elsewhere) = (root.join("book"), root.join("elsewhere"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let mut s = Session::new();
        s.execute("book.new", &json!({"path": inside.join("Guide.dcbook").to_string_lossy()})).unwrap();
        for path in [inside.join("ch1.designcraft"), elsewhere.join("mine.designcraft")] {
            s.execute("file.new", &json!({})).unwrap();
            s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
            s.execute("book.add", &json!({"path": path.to_string_lossy()})).unwrap();
            s.execute("file.close", &json!({})).unwrap();
        }

        // What the UI asks about: the one chapter elsewhere.
        for bad_command in [json!(5), json!(null), json!(["book.paginate"])] {
            assert!(s.execute("book.outsideFolder", &json!({"command": bad_command})).is_err(), "{bad_command}: not a command name");
        }
        let asked = s.execute("book.outsideFolder", &json!({})).unwrap();
        let outside = asked["chapters"].as_array().expect("the chapters are listed").clone();
        assert_eq!(outside.len(), 1, "one chapter is outside the book's folder: {outside:?}");
        assert!(outside[0].as_str().unwrap_or_default().contains("mine.designcraft"), "{outside:?}");

        // Without consent neither update writes anything, the chapter beside the book included,
        // and the refusal names the chapter it is about.
        let mine = elsewhere.join("mine.designcraft");
        let before = (std::fs::read(inside.join("ch1.designcraft")).unwrap(), std::fs::read(&mine).unwrap());
        for command in ["book.paginate", "book.syncStyles"] {
            let e = s.execute(command, &json!({})).unwrap_err().to_string();
            assert!(e.contains("mine.designcraft") && e.contains("allowOutside"), "{command}: {e}");
            for no in [json!({"allowOutside": false}), json!({"allowOutside": "yes"})] {
                assert!(s.execute(command, &no).is_err(), "{command} with {no}: only `true` is consent");
            }
        }
        let after = (std::fs::read(inside.join("ch1.designcraft")).unwrap(), std::fs::read(&mine).unwrap());
        assert!(before == after, "a refused update rewrote a chapter");

        // With consent both run, and say which chapters elsewhere they wrote.
        let r = s.execute("book.paginate", &json!({"allowOutside": true})).unwrap();
        assert_eq!(r["outsideFolder"], json!(outside));
        assert_ne!(std::fs::read(&mine).unwrap(), before.1, "the consented update wrote the chapter");
        let r = s.execute("book.syncStyles", &json!({"allowOutside": true})).unwrap();
        assert_eq!(r["outsideFolder"].as_array().map(Vec::len), Some(1));

        // A book whose chapters are all beside it reports nothing.
        let mut s = Session::new();
        s.execute("book.new", &json!({"path": inside.join("Tidy.dcbook").to_string_lossy()})).unwrap();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.saveAs", &json!({"path": inside.join("only.designcraft").to_string_lossy()})).unwrap();
        s.execute("book.add", &json!({"path": inside.join("only.designcraft").to_string_lossy()})).unwrap();
        s.execute("file.close", &json!({})).unwrap();
        let r = s.execute("book.paginate", &json!({})).unwrap();
        assert_eq!(r["outsideFolder"], json!([]), "nothing to ask about");

        // An empty book answers in the same shape, rather than leaving the field out.
        let mut s = Session::new();
        s.execute("book.new", &json!({"path": inside.join("Empty.dcbook").to_string_lossy()})).unwrap();
        let r = s.execute("book.paginate", &json!({})).unwrap();
        assert_eq!(r["outsideFolder"], json!([]), "an empty book answers in the same shape");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_book_file_is_a_dcbook_in_any_case() {
        for name in ["Field Guide.dcbook", "BOOK.DCBOOK", "/tmp/plan/DcBook.dcbook"] {
            assert!(super::is_book_file(name), "{name} is a book file");
        }
        // Anything else opens as a document: another extension, no extension at all, or a folder
        // that merely ends in the book extension.
        for name in ["a.designcraft", "book.dcbook.txt", "dcbook", "/tmp/x.dcbook/a.designcraft", ""] {
            assert!(!super::is_book_file(name), "{name} is not a book file");
        }
    }

    fn reorder_fixture() -> std::result::Result<(tempfile::TempDir, Session), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("order.dcbook");
        std::fs::write(&path, serde_json::to_vec(&json!({"documents":["A", "B", "C", "D", "E"], "styleSource":1}))?)?;
        let mut s = Session::new();
        s.execute("book.open", &json!({"path":path}))?;
        Ok((dir, s))
    }

    #[test]
    fn book_move_final_index_persists_reload_and_preserves_source() {
        for (from, to, expected) in [
            (0, 4, vec!["B", "C", "D", "E", "A"]),
            (4, 0, vec!["E", "A", "B", "C", "D"]),
            (3, 1, vec!["A", "D", "B", "C", "E"]),
            (1, 3, vec!["A", "C", "D", "B", "E"]),
            (2, 2, vec!["A", "B", "C", "D", "E"]),
        ] {
            let (_dir, mut s) = reorder_fixture().unwrap();
            let path = s.book.as_ref().unwrap().path.clone();
            let before = std::fs::read(&path).unwrap();
            let result = s.execute("book.move", &json!({"from":from, "to":to})).unwrap();
            assert_eq!(result["moved"], from != to);
            let b = s.book.as_ref().unwrap();
            assert_eq!(b.documents, expected);
            assert_eq!(b.documents[b.style_source], "B");
            assert_eq!(b.numbering_needs_update, from != to);
            if from == to {
                assert_eq!(std::fs::read(&path).unwrap(), before);
            }
            s.execute("book.save", &json!({})).unwrap();
            s.execute("book.close", &json!({})).unwrap();
            s.execute("book.open", &json!({"path":path})).unwrap();
            let b = s.book.as_ref().unwrap();
            assert_eq!(b.documents, expected);
            assert_eq!(b.documents[b.style_source], "B");
            assert_eq!(b.numbering_needs_update, from != to);
        }
    }

    #[test]
    fn book_move_invalid_indices_change_nothing_and_a_failed_save_keeps_the_move_unsaved() {
        let (dir, mut s) = reorder_fixture().unwrap();
        let path = s.book.as_ref().unwrap().path.clone();
        let before = std::fs::read(&path).unwrap();
        for params in [
            json!({"from":5,"to":0}),
            json!({"from":0,"to":5}),
            json!({"from":-1,"to":0}),
            json!({"from":0,"to":-1}),
            json!({"from":0}),
            json!({"from":u64::MAX,"to":0}),
        ] {
            assert!(s.execute("book.move", &params).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), before);
            assert_eq!(s.book.as_ref().unwrap().documents, ["A", "B", "C", "D", "E"]);
        }
        // The move changes only the session's book; the manifest may not be written, so Save Book fails and the move
        // stays unsaved.
        let elsewhere = tempfile::tempdir().unwrap();
        let roots = crate::file_access::AutomationRoots::new(&[dir.path()], &[elsewhere.path()]).unwrap().unwrap();
        let error = crate::file_access::confine(Some(&roots), || {
            s.execute("book.move", &json!({"from":0,"to":4}))?;
            s.execute("book.save", &json!({}))
        })
        .unwrap_err();
        assert!(error.to_string().contains("write root"), "{error}");
        let b = s.book.as_ref().unwrap();
        assert_eq!(b.documents, ["B", "C", "D", "E", "A"]);
        assert_eq!(b.documents[b.style_source], "B");
        assert!(b.numbering_needs_update && b.modified);
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn opening_an_open_chapter_switches_to_its_tab() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n).to_string_lossy().to_string();
        let mut s = Session::new();
        s.execute("book.new", &json!({"path": p("book.dcbook")})).unwrap();
        for name in ["a.designcraft", "b.designcraft"] {
            s.execute("file.new", &json!({})).unwrap();
            s.execute("file.saveAs", &json!({"path": p(name)})).unwrap();
            s.execute("book.add", &json!({"path": p(name)})).unwrap();
            s.execute("file.close", &json!({})).unwrap();
        }
        s.execute("book.openDocument", &json!({"index": 0})).unwrap();
        let first = s.doc().unwrap().uid;
        s.execute("book.openDocument", &json!({"index": 0})).unwrap();
        assert_eq!(s.documents().len(), 1);
        s.execute("book.openDocument", &json!({"index": 1})).unwrap();
        assert_eq!(s.documents().len(), 2);
        // From another tab, the open chapter comes forward.
        let r = s.execute("book.openDocument", &json!({"index": 0})).unwrap();
        assert_eq!(r["index"], 0);
        assert_eq!(s.documents().len(), 2);
        assert_eq!(s.doc().unwrap().uid, first);
    }

    #[test]
    fn book_numbering_resolves_chapter_numbers_in_order() {
        let dir = std::env::temp_dir().join(format!("dc-book-chapters-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().to_string();
        let mut s = Session::new();
        s.execute("book.new", &json!({"path": p("Field Guide.dcbook")})).unwrap();
        let chapters = [
            ("a.designcraft", json!({"style": "upperRoman"})),
            ("b.designcraft", json!({"source": "sameAsPrevious"})),
            ("c.designcraft", json!({})),
            ("d.designcraft", json!({"start": 7, "style": "lowerLetters"})),
            ("e.designcraft", json!({})),
        ];
        for (name, numbering) in &chapters {
            s.execute("file.new", &json!({})).unwrap();
            if numbering.as_object().is_some_and(|o| !o.is_empty()) {
                s.execute("layout.chapterNumbering", numbering).unwrap();
            }
            s.execute("file.saveAs", &json!({"path": p(name)})).unwrap();
            s.execute("book.add", &json!({"path": p(name)})).unwrap();
            // Book updates write closed chapters only.
            s.execute("file.close", &json!({})).unwrap();
        }
        let r = s.execute("book.paginate", &json!({})).unwrap();
        // Same as previous takes the number, written in the document's own style.
        assert_eq!(r["chapters"], json!(["I", "1", "2", "g", "8"]));
        assert_eq!(super::load(&p("e.designcraft")).unwrap().settings.chapter_number, 8);
        // An open chapter (e) names its book.
        s.execute("file.open", &json!({"path": p("e.designcraft")})).unwrap();
        assert_eq!(s.execute("layout.chapterNumbering", &json!({})).unwrap()["book"], "Field Guide");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn book_paginates_syncs_and_exports() {
        let dir = std::env::temp_dir().join(format!("dc-book-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().to_string();
        let mut s = Session::new();
        for (name, pages, style) in [("a.designcraft", 3, "Chapter Head"), ("b.designcraft", 2, "Other")] {
            s.execute("file.new", &json!({"pages": pages})).unwrap();
            s.execute("style.paragraph.create", &json!({"name": style, "chars": {"size": 20}})).unwrap();
            s.execute("file.saveAs", &json!({"path": p(name)})).unwrap();
            s.execute("file.close", &json!({})).unwrap();
        }
        s.execute("book.new", &json!({"path": p("book.dcbook")})).unwrap();
        s.execute("book.add", &json!({"path": p("a.designcraft")})).unwrap();
        s.execute("book.add", &json!({"path": p("b.designcraft")})).unwrap();
        let l = s.execute("book.list", &json!({})).unwrap();
        assert_eq!(l["documents"][1]["firstPage"], 4);
        assert_eq!(s.execute("book.paginate", &json!({})).unwrap()["pages"], 5);
        let b = super::load(&p("b.designcraft")).unwrap();
        assert_eq!(b.page_name(0), "4", "continues after the first document");
        assert_eq!(s.execute("book.syncStyles", &json!({})).unwrap()["synced"], 1);
        assert!(super::load(&p("b.designcraft")).unwrap().styles.para("Chapter Head").is_some());
        let r = s.execute("book.exportPdf", &json!({})).unwrap();
        assert_eq!(r["pages"], 5);
        let bytes = super::super::file::base64_decode(r["base64"].as_str().unwrap());
        assert_eq!(designcraft_render::pdf_page_count(&bytes), Some(5));
        // A fresh session reopens the saved book.
        s.execute("book.save", &json!({})).unwrap();
        let mut t = Session::new();
        assert_eq!(t.execute("book.open", &json!({"path": p("book.dcbook")})).unwrap()["documents"], 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn paginating_puts_even_numbered_pages_on_the_left() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n).to_string_lossy().to_string();
        let mut s = Session::new();
        for (name, pages) in [("a.designcraft", 3), ("b.designcraft", 2)] {
            s.execute("file.new", &json!({"pages": pages, "facingPages": true})).unwrap();
            s.execute("file.saveAs", &json!({"path": p(name)})).unwrap();
            s.execute("file.close", &json!({})).unwrap();
        }
        s.execute("book.new", &json!({"path": p("book.dcbook")})).unwrap();
        s.execute("book.add", &json!({"path": p("a.designcraft")})).unwrap();
        s.execute("book.add", &json!({"path": p("b.designcraft")})).unwrap();
        s.execute("book.paginate", &json!({})).unwrap();
        let b = super::load(&p("b.designcraft")).unwrap();
        let sides: Vec<_> = b.spreads.iter().flat_map(|sp| &sp.pages).map(|page| page.side).collect();
        assert_eq!(sides, [designcraft_doc::PageSide::Left, designcraft_doc::PageSide::Right], "pages 4 and 5");
        assert_eq!(b.spreads.len(), 1, "4 and 5 face each other");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_source_style_defined_twice_keeps_its_last_definition() {
        let list = [("a", 1), ("b", 2), ("a", 3), ("c", 4)];
        let kept: Vec<_> = super::keep_last(&list, |x| x.0).into_iter().copied().collect();
        // As the one-style-at-a-time loop left them: each name once, at its last position.
        assert_eq!(kept, [("b", 2), ("a", 3), ("c", 4)]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open_book_fixture(path: &std::path::Path, documents: &[&str], style_source: usize) -> Session {
        let book = super::Book {
            path: path.to_str().unwrap().to_string(),
            documents: documents.iter().map(|path| path.to_string()).collect(),
            style_source,
            ..Default::default()
        };
        super::save(&book).unwrap();
        let mut s = Session::new();
        s.execute("book.open", &json!({"path": book.path})).unwrap();
        s
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn assert_book_style_source(s: &mut Session, path: &std::path::Path, index: usize, source: Option<&str>) {
        s.execute("book.save", &json!({})).unwrap();
        let mut reopened = Session::new();
        reopened.execute("book.open", &json!({"path": path.to_str().unwrap()})).unwrap();
        for book in [s.book.as_ref().unwrap(), reopened.book.as_ref().unwrap()] {
            assert_eq!(book.style_source, index, "{book:?}");
            assert_eq!(book.documents.get(index).map(String::as_str), source, "{book:?}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn adding_a_chapter_keeps_the_existing_style_source() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("book.dcbook");
        let inserted = dir.path().join("inserted.designcraft");
        let inserted = inserted.to_str().unwrap();
        let doc = designcraft_doc::Document::new(&Default::default());
        std::fs::write(inserted, designcraft_format::save(&doc).unwrap()).unwrap();
        let chapters = ["a.designcraft", "b.designcraft", "c.designcraft"];
        for (documents, source, at, expected_index, expected_source) in [
            (&chapters[..], 1, 0, 2, Some("b.designcraft")),
            (&chapters[..], 1, 1, 2, Some("b.designcraft")),
            (&chapters[..], 1, 2, 1, Some("b.designcraft")),
            (&chapters[..], 1, 3, 1, Some("b.designcraft")),
            (&[][..], 0, 0, 0, Some(inserted)),
            (&chapters[..], 3, 0, 3, Some("c.designcraft")),
            (&chapters[..], usize::MAX, 0, usize::MAX, None),
        ] {
            let mut s = open_book_fixture(&path, documents, source);
            s.execute("book.add", &json!({"path": inserted, "at": at})).unwrap();
            assert_book_style_source(&mut s, &path, expected_index, expected_source);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn removing_a_chapter_keeps_a_surviving_style_source() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("book.dcbook");
        let chapters = ["a.designcraft", "b.designcraft", "c.designcraft"];
        for (documents, source, removed, expected_index, expected_source) in [
            (&chapters[..], 1, 0, 0, Some("b.designcraft")),
            (&chapters[..], 2, 0, 1, Some("c.designcraft")),
            (&chapters[..], 1, 2, 1, Some("b.designcraft")),
            (&chapters[..], 0, 2, 0, Some("a.designcraft")),
            (&chapters[..], 1, 1, 1, Some("c.designcraft")),
            (&chapters[..], 2, 2, 0, Some("a.designcraft")),
            (&chapters[..1], 0, 0, 0, None),
            (&chapters[..], 3, 0, 0, Some("b.designcraft")),
            (&chapters[..], usize::MAX, 0, 0, Some("b.designcraft")),
        ] {
            let mut s = open_book_fixture(&path, documents, source);
            s.execute("book.remove", &json!({"index": removed})).unwrap();
            assert_book_style_source(&mut s, &path, expected_index, expected_source);
        }
    }

    #[test]
    fn book_pdf_preparation_error_names_member_and_placed_asset() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let pdf = s.execute("file.exportPdf", &json!({})).unwrap();
        let mut bytes = super::super::file::base64_decode(pdf["base64"].as_str().unwrap());
        bytes[5..8].copy_from_slice(b"2.0");
        s.execute("file.place", &json!({"base64":super::super::file::base64_encode(&bytes),"name":"unsupported-logo.pdf","x":72,"y":72})).unwrap();
        s.execute("file.saveAs", &json!({"path":dir.path().join("bad-member.designcraft")})).unwrap();
        s.execute("file.close", &json!({})).unwrap();
        s.execute("book.new", &json!({"path":dir.path().join("test.dcbook")})).unwrap();
        s.execute("book.add", &json!({"path":dir.path().join("bad-member.designcraft")})).unwrap();
        let output = dir.path().join("must-not-exist.pdf");
        let error = s.execute("book.exportPdf", &json!({"path":output})).unwrap_err().to_string();
        assert!(error.contains("bad-member.designcraft") && error.contains("unsupported-logo.pdf") && error.contains("2.0"), "{error}");
        assert!(!output.exists());
    }
}
