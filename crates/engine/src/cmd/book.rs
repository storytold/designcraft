//! Books (File › New / Open Book): an ordered list of documents with continuous page numbers,
//! styles synchronised from a style source, and one PDF for the whole book. Saved as `.dcbook`.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{CommandSpec, always, bad, cmd, ok, str_param};
use crate::{EngineError, Result, Session};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Book {
    #[serde(skip)]
    pub path: String,
    pub documents: Vec<String>,
    /// Index of the style source document.
    pub style_source: usize,
}

fn has_book(s: &Session) -> std::result::Result<(), String> {
    if s.book.is_some() { Ok(()) } else { Err("no book open".into()) }
}

fn no_book() -> EngineError {
    bad("book", "no book open")
}

#[cfg(not(target_arch = "wasm32"))]
fn save(b: &Book) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(b).map_err(|e| EngineError::Other(e.to_string()))?;
    crate::io::write_file(&b.path, &bytes).map_err(EngineError::Other)
}

#[cfg(target_arch = "wasm32")]
fn save(_: &Book) -> Result<()> {
    Err(EngineError::Other("books need a file system".into()))
}

/// A chapter's file, resolved against the book's file. A chapter on another computer (other than
/// the book's own network share) or a device is not opened ([`crate::io::document_path`]).
fn chapter(b: &Book, path: &str) -> Result<String> {
    crate::io::document_path(path, Some(std::path::Path::new(&b.path)))
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|why| EngineError::Other(format!("{path}: {why}")))
}

/// Every chapter's file ([`chapter`]), in order.
fn chapters(b: &Book) -> Result<Vec<String>> {
    b.documents.iter().map(|path| chapter(b, path)).collect()
}

fn load(path: &str) -> Result<designcraft_doc::Document> {
    #[cfg(not(target_arch = "wasm32"))]
    let bytes = crate::io::read_file(path).map_err(EngineError::Other)?;
    #[cfg(target_arch = "wasm32")]
    let bytes: Vec<u8> = {
        let _ = path;
        vec![]
    };
    if craft_file_formats::detect(path, &bytes) == Some(craft_file_formats::Format::Idml) {
        return super::interchange::import_idml_confined(&bytes, Some(std::path::Path::new(path)))
            .map_err(|e| EngineError::Other(format!("{path}: {e}")));
    }
    super::file::from_bytes(&bytes).map_err(|e| EngineError::Other(format!("{path}: {e}")))
}

#[cfg(not(target_arch = "wasm32"))]
const MAX_BATCH_CHAPTERS: usize = 4096;

/// A batch keeps only bounded path records in memory. Chapter snapshots live in a private
/// temporary directory; only one document and serialized blob are live while staging.
#[cfg(not(target_arch = "wasm32"))]
struct ChapterBatch {
    directory: tempfile::TempDir,
    chapters: Vec<(String, tempfile::TempPath)>,
    command: &'static str,
}

#[cfg(not(target_arch = "wasm32"))]
impl ChapterBatch {
    fn new(chapters: usize, command: &'static str) -> Result<Self> {
        if chapters > MAX_BATCH_CHAPTERS {
            return Err(bad(command, format!("a book update supports at most {MAX_BATCH_CHAPTERS} chapters")));
        }
        let directory = tempfile::Builder::new()
            .prefix(".designcraft-book-")
            .tempdir()
            .map_err(|e| EngineError::Other(format!("{command}: cannot stage chapter changes: {e}")))?;
        Ok(Self { directory, chapters: Vec::with_capacity(chapters), command })
    }

    fn stage(&mut self, path: &str, doc: &designcraft_doc::Document) -> Result<()> {
        use std::io::Write;

        // Propagate serialization errors; an empty fallback must never replace a chapter.
        let bytes = designcraft_format::save(doc).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        let mut file = tempfile::Builder::new()
            .prefix("chapter-")
            .tempfile_in(self.directory.path())
            .map_err(|e| EngineError::Other(format!("{path}: cannot stage changes: {e}")))?;
        file.write_all(&bytes).map_err(|e| EngineError::Other(format!("{path}: cannot stage changes: {e}")))?;
        self.chapters.push((path.to_string(), file.into_temp_path()));
        Ok(())
    }

    fn commit(self) -> Result<()> {
        self.commit_with(|path, staged| crate::io::replace_with(path, staged))
    }

    fn commit_with(self, mut write: impl FnMut(&std::path::Path, &std::path::Path) -> std::io::Result<()>) -> Result<()> {
        let mut completed = Vec::with_capacity(self.chapters.len());
        for (path, staged) in self.chapters {
            if let Err(e) = write(std::path::Path::new(&path), &staged) {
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
fn paginate(s: &Session) -> Result<Value> {
    let b = s.book.as_ref().ok_or_else(no_book)?;
    if b.documents.is_empty() {
        return Ok(json!({"pages": 0, "chapters": []}));
    }
    let mut batch = ChapterBatch::new(b.documents.len(), "book.paginate")?;
    let mut next = 1u32;
    let mut chapter = 0u32;
    let mut chapters = Vec::with_capacity(b.documents.len());
    for path in &self::chapters(b)? {
        writable_chapter(s, path, "book.paginate")?;
        let mut d = load(path)?;
        start_at(&mut d, next);
        let pages = u32::try_from(d.page_count()).map_err(|_| bad("book.paginate", "too many pages for continuous numbering"))?;
        next = next.checked_add(pages).ok_or_else(|| bad("book.paginate", "too many pages for continuous numbering"))?;
        chapter = match d.settings.chapter_source {
            designcraft_doc::ChapterSource::Automatic => chapter.saturating_add(1),
            designcraft_doc::ChapterSource::UserDefined => d.settings.chapter_number.max(1),
            designcraft_doc::ChapterSource::SameAsPrevious => chapter.max(1),
        };
        d.settings.chapter_number = chapter;
        chapters.push(d.chapter_label());
        batch.stage(path, &d)?;
    }
    batch.commit()?;
    Ok(json!({"pages": next - 1, "chapters": chapters}))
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
fn sync_styles(s: &Session) -> Result<Value> {
    let b = s.book.as_ref().ok_or_else(no_book)?;
    let mut batch = ChapterBatch::new(b.documents.len(), "book.syncStyles")?;
    let paths = chapters(b)?;
    let src_path = paths.get(b.style_source).ok_or_else(|| bad("book.syncStyles", "the book is empty"))?;
    let src = load(src_path)?;
    let styles = src.styles.clone();
    let swatches = src.swatches.clone();
    drop(src);
    // A name the source defines twice keeps its last definition, at its last position.
    let paragraph = keep_last(&styles.paragraph, |x| x.name.as_str());
    let character = keep_last(&styles.character, |x| x.name.as_str());
    let (paragraph_names, character_names): (HashSet<&str>, HashSet<&str>) =
        (paragraph.iter().map(|x| x.name.as_str()).collect(), character.iter().map(|x| x.name.as_str()).collect());
    let mut n = 0;
    for (i, path) in paths.iter().enumerate() {
        if i == b.style_source {
            continue;
        }
        writable_chapter(s, path, "book.syncStyles")?;
        let mut d = load(path)?;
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
        batch.stage(path, &d)?;
        n += 1;
    }
    batch.commit()?;
    Ok(json!({"synced": n}))
}

#[cfg(target_arch = "wasm32")]
fn paginate(_: &Session) -> Result<Value> {
    Err(EngineError::Other("books need a file system".into()))
}

#[cfg(target_arch = "wasm32")]
fn sync_styles(_: &Session) -> Result<Value> {
    Err(EngineError::Other("books need a file system".into()))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "book/safety_tests.rs"]
mod safety_tests;

/// `book.exportPdf` options a merge of several chapters would silently lose.
#[cfg(not(target_arch = "wasm32"))]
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

/// Every chapter's PDF, written with `file.exportPdf`'s options, as one file. `pages` counts
/// through the whole book. Pages from a single chapter are that chapter's PDF as it is.
#[cfg(not(target_arch = "wasm32"))]
fn export_pdf(s: &Session, p: &Value) -> Result<(Vec<u8>, usize, Vec<String>)> {
    export_pdf_with(s, p, load)
}

/// [`export_pdf`] reading chapters with `read`.
#[cfg(not(target_arch = "wasm32"))]
fn export_pdf_with(s: &Session, p: &Value, mut read: impl FnMut(&str) -> Result<designcraft_doc::Document>) -> Result<(Vec<u8>, usize, Vec<String>)> {
    const ID: &str = "book.exportPdf";
    let b = s.book.clone().ok_or_else(no_book)?;
    let paths = chapters(&b)?;
    // One chapter's model at a time (#2154): count its pages and drop it, read it again to export.
    let counts = paths.iter().map(|path| read(path).map(|d| d.page_count())).collect::<Result<Vec<_>>>()?;
    let total = counts.iter().sum();
    super::export::check_pdf_options(p, total)?;
    // Each contributing chapter, with its own 1-based pages (`None`: all of them).
    let parts: Vec<(usize, Option<Vec<usize>>)> = match super::export::pages_param(ID, p, total)? {
        None => (0..paths.len()).map(|i| (i, None)).collect(),
        Some(pages) => {
            let mut parts: Vec<(usize, Option<Vec<usize>>)> = Vec::new();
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
    };
    let merge = parts.len() > 1;
    if merge {
        refuse_unmergeable(p)?;
    }
    let mut warnings = Vec::new();
    let mut files = Vec::new();
    for (i, pages) in parts {
        let Some(path) = paths.get(i) else { continue };
        let mut d = read(path)?;
        // The chapter's own fonts, for this export (skipped font files are logged).
        let _fonts = super::file::load_document_fonts(&mut d, path).0;
        let mut options = p.as_object().cloned().unwrap_or_default();
        if let Some(pages) = pages {
            options.insert("pages".into(), json!(pages));
        } else {
            options.remove("pages");
        }
        let (options, cache) = (Value::Object(options), designcraft_compose::Cache::new());
        let r = super::export::pdf_report(&d, &cache, &options)?;
        let unfit = super::export::unfit_text_warnings(&d, &cache, &options)?;
        warnings.extend(r.warnings.into_iter().chain(unfit).map(|w| format!("{path}: {w}")));
        if merge && d.spreads.iter().any(|sp| sp.pages.iter().any(|pg| pg.transition.is_some())) {
            warnings.push(format!("{path}: page transitions are lost when chapters are merged"));
        }
        files.push((r.bytes, r.pages));
    }
    if !merge && let Some((bytes, pages)) = files.pop() {
        return Ok((bytes, pages, warnings));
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
    Ok((bytes, pages, warnings))
}

#[cfg(target_arch = "wasm32")]
fn export_pdf(_: &Session, _: &Value) -> Result<(Vec<u8>, usize, Vec<String>)> {
    Err(EngineError::Other("books need a file system".into()))
}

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

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "book.new", "New Book", ["File", "New"], None, "{path} — an empty book file (.dcbook)", always, |s, p| {
            let path = str_param(p, "path").ok_or_else(|| bad("book.new", "`path` required"))?.to_string();
            let b = Book { path, ..Default::default() };
            save(&b)?;
            s.book = Some(b);
            ok()
        }),
        cmd!(noundo "book.open", "Open Book", [], None, "{path} → {documents}", always, |s, p| {
            let path = str_param(p, "path").ok_or_else(|| bad("book.open", "`path` required"))?.to_string();
            #[cfg(not(target_arch = "wasm32"))]
            let text = crate::io::read_to_string(&path).map_err(EngineError::Other)?;
            #[cfg(target_arch = "wasm32")]
            let text = String::new();
            let mut b: Book = serde_json::from_str(&text).map_err(|e| bad("book.open", format!("not a book: {e}")))?;
            b.path = path;
            let n = b.documents.len();
            s.book = Some(b);
            Ok(json!({"documents": n}))
        }),
        cmd!(noundo "book.close", "Close Book", [], None, "{}", has_book, |s, _| {
            s.book = None;
            ok()
        }),
        cmd!(noundo "book.add", "Add Document", [], None, "{path, at?: index}", has_book, |s, p| {
            let path = str_param(p, "path").ok_or_else(|| bad("book.add", "`path` required"))?.to_string();
            load(&path)?;
            let mut b = s.book.as_ref().ok_or_else(no_book)?.clone();
            let at = p.get("at").and_then(Value::as_u64).map_or(b.documents.len(), |i| (i as usize).min(b.documents.len()));
            // Keep a valid existing source attached to its chapter when inserting before it.
            let shift_source = b.style_source < b.documents.len() && at <= b.style_source;
            b.documents.insert(at, path);
            if shift_source {
                b.style_source += 1;
            }
            save(&b)?;
            s.book = Some(b);
            ok()
        }),
        cmd!(noundo "book.remove", "Remove Document", [], None, "{index}", has_book, |s, p| {
            let i = p.get("index").and_then(Value::as_u64).ok_or_else(|| bad("book.remove", "`index` required"))? as usize;
            let mut b = s.book.as_ref().ok_or_else(no_book)?.clone();
            if i >= b.documents.len() {
                return Err(bad("book.remove", format!("no document {i}")));
            }
            b.documents.remove(i);
            if i < b.style_source {
                b.style_source -= 1;
            }
            if b.style_source >= b.documents.len() {
                b.style_source = 0;
            }
            save(&b)?;
            s.book = Some(b);
            ok()
        }),
        cmd!(noundo "book.styleSource", "Style Source", [], None, "{index}", has_book, |s, p| {
            let i = p.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
            let mut b = s.book.as_ref().ok_or_else(no_book)?.clone();
            if i >= b.documents.len() {
                return Err(bad("book.styleSource", format!("no document {i}")));
            }
            b.style_source = i;
            save(&b)?;
            s.book = Some(b);
            ok()
        }),
        cmd!(query "book.list", "Book", [], None, "{} → {path, styleSource, documents: [{path, pages, firstPage}]}", has_book, |s, _| {
            let b = s.book.as_ref().ok_or_else(no_book)?;
            let mut first = 1usize;
            let mut docs = Vec::new();
            for p in &b.documents {
                let pages = chapter(b, p).and_then(|p| load(&p)).map(|d| d.page_count()).unwrap_or(0);
                docs.push(json!({"path": p, "pages": pages, "firstPage": first}));
                first = first.saturating_add(pages);
            }
            Ok(json!({"path": b.path, "styleSource": b.style_source, "documents": docs}))
        }),
        cmd!(noundo "book.paginate", "Update Numbering", [], None, "{} — each document starts numbering where the previous one ended, and takes its chapter number (automatic: one more than the previous document's; same as previous; or its own start) (files are saved) → {pages, chapters}", has_book, |s, _| {
            paginate(s)
        }),
        cmd!(noundo "book.syncStyles", "Synchronize Book", [], None, "{} — paragraph and character styles and swatches of the style source go into every document (by name)", has_book, |s, _| {
            sync_styles(s)
        }),
        cmd!(noundo "book.exportPdf", "Export Book to PDF…", [], None, "{path?, pages?: \"1-3,5\" or [n] (counted through the book, in book order), …the options of file.exportPdf (bleed, marks, spreads, flatten, compressImages, title; standard, tagged, media, author, created and view options only when the pages come from one chapter)} — every document in order as one PDF → {path, bytes, pages, warnings} (no path: {base64, …})", has_book, |s, p| {
            let (bytes, pages, warnings) = export_pdf(s, p)?;
            match str_param(p, "path") {
                Some(path) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    crate::io::write_file(path, &bytes).map_err(EngineError::Other)?;
                    Ok(json!({"path": path, "bytes": bytes.len(), "pages": pages, "warnings": warnings}))
                }
                None => Ok(json!({"base64": super::file::base64_encode(&bytes), "bytes": bytes.len(), "pages": pages, "warnings": warnings})),
            }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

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
        // A fresh session reopens the book.
        let mut t = Session::new();
        assert_eq!(t.execute("book.open", &json!({"path": p("book.dcbook")})).unwrap()["documents"], 2);
        std::fs::remove_dir_all(&dir).ok();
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
        };
        super::save(&book).unwrap();
        let mut s = Session::new();
        s.execute("book.open", &json!({"path": book.path})).unwrap();
        s
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn assert_book_style_source(s: &Session, path: &std::path::Path, index: usize, source: Option<&str>) {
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
            assert_book_style_source(&s, &path, expected_index, expected_source);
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
            assert_book_style_source(&s, &path, expected_index, expected_source);
        }
    }
}
