//! Checked Book TOC snapshots with at most one explicitly permitted live participant. No candidate pass writes a user file.
use super::super::bad;
use super::super::toc::{book_toc, one_book_toc};
use super::{
    Book, ChapterBatch, MAX_BATCH_CHAPTERS, Numbering, allowed_outside, chapters, identity, load, no_book, save_unless_changed, within_batch_limit,
    writable_chapter, written_outside,
};
use crate::{EngineError, Result, Session};
use designcraft_doc::{Document, Toc, TocScope};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

const PASSES: usize = 4;
const INPUT_LIMIT: u64 = 128 << 20;
const STATE_LIMIT: usize = 4 << 20;
const REFRESH: &str = "book.refreshToc";
const STALE: &str =
    "The Book Table of Contents is out of date or unverifiable. Save and close all Book documents, then Refresh Table of Contents before exporting.";

pub(super) fn closed(s: &Session) -> Result<()> {
    participants(s, None)
}

fn participants(s: &Session, permitted: Option<u64>) -> Result<()> {
    let b = s.book.as_ref().ok_or_else(no_book)?;
    if b.documents.len() > MAX_BATCH_CHAPTERS {
        return Err(bad(REFRESH, "at most 4096 Book documents are supported"));
    }
    for path in chapters(b)? {
        let id = identity(&path)?;
        for open in &s.docs {
            if open.path.as_ref().is_some_and(|p| identity(p).is_ok_and(|p| p == id)) && Some(open.uid) != permitted {
                return Err(bad(
                    REFRESH,
                    if permitted.is_some() {
                        format!("Close the other Book documents before updating the Entire Book Table of Contents. Open participant: {path}")
                    } else {
                        format!(
                            "Book document {path} is open. Save and close all Book documents, including the TOC document, then Refresh Table of Contents."
                        )
                    },
                ));
            }
        }
    }
    Ok(())
}

/// Whether the Book has an Entire Book table of contents; stops at the first one.
fn configured(s: &Session) -> Result<bool> {
    let b = s.book.as_ref().ok_or_else(no_book)?;
    if open_book_toc(s)? {
        return Ok(true);
    }
    // Discovery reads whole chapters, so it keeps to the limits of a snapshot; past them the Book can't be verified.
    if b.documents.len() > MAX_BATCH_CHAPTERS {
        return Err(bad(REFRESH, "at most 4096 Book documents are supported"));
    }
    let mut total = 0u64;
    for path in chapters(b)? {
        total = total.saturating_add(crate::io::metadata(&path).map_err(|e| bad(REFRESH, e.to_string()))?.len());
        if total > INPUT_LIMIT {
            return Err(bad(REFRESH, "Book TOC snapshots support at most 128 MiB of source files"));
        }
        if book_toc(&load(&path)?).is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether an open Book document holds an Entire Book table of contents, saved or not, so an
/// unsaved scope change in a participant cannot silently bypass export validation.
pub(super) fn open_book_toc(s: &Session) -> Result<bool> {
    let b = s.book.as_ref().ok_or_else(no_book)?;
    let open: Vec<PathBuf> =
        s.docs.iter().filter(|st| book_toc(&st.doc).is_some()).filter_map(|st| st.path.as_deref().and_then(|p| identity(p).ok())).collect();
    if open.is_empty() {
        return Ok(false);
    }
    for path in chapters(b)? {
        if identity(&path).is_ok_and(|id| open.contains(&id)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Every chapter is a possible write, as for Update Numbering, so one outside the book's folder
/// needs the caller's consent (`allowOutside`) before anything is read or written (#1597).
fn outside_consent(s: &Session, command: &str, p: &Value) -> Result<()> {
    // Without a Book the snapshot says what is missing.
    let Some(b) = s.book.as_ref() else { return Ok(()) };
    within_batch_limit(b.documents.len(), command)?;
    allowed_outside(command, &written_outside(b, REFRESH), p)
}

struct Chapter {
    /// As the manifest stores it: the freshness checkpoint names chapters by it, not by their location on this computer.
    name: String,
    path: String,
    identity: PathBuf,
    bytes: Vec<u8>,
    original: Value,
    doc: Document,
    _fonts: Option<Arc<crate::FontScope>>,
}

struct Live {
    uid: u64,
    revision: u64,
    original: Arc<Document>,
    selection: designcraft_doc::Selection,
}

/// Session-only confirmation; never represents freshness of unsaved disk content.
pub(crate) struct PendingToc {
    uid: u64,
    book_identity: PathBuf,
    state: Value,
}

pub(super) struct Snapshot {
    book: Book,
    book_identity: PathBuf,
    book_bytes: Vec<u8>,
    chapters: Vec<Chapter>,
    by_identity: HashMap<PathBuf, usize>,
    toc_identity: PathBuf,
    live: Option<Live>,
    /// Each pass also regenerates the TOC document's Current Document tables.
    all: bool,
    /// The entries of each table the last pass regenerated, by story.
    regenerated: HashMap<u64, usize>,
}

impl Snapshot {
    fn load(s: &Session, writing: bool) -> Result<Self> {
        Self::load_with(s, writing, None)
    }
    fn load_with(s: &Session, writing: bool, candidate: Option<(Document, designcraft_doc::Selection)>) -> Result<Self> {
        let live = if let Some((_, selection)) = &candidate {
            let st = s.doc()?;
            let path = st.path.as_ref().ok_or_else(|| bad(REFRESH, "Save this document before creating an Entire Book Table of Contents."))?;
            identity(path).map_err(|e| bad(REFRESH, format!("Can't find this document's file to create an Entire Book Table of Contents: {e}")))?;
            super::active_member(s)?;
            Some(Live { uid: st.uid, revision: st.revision, original: st.doc.clone(), selection: selection.clone() })
        } else {
            None
        };
        participants(s, live.as_ref().map(|l| l.uid))?;
        let live_id =
            if live.is_some() { Some(identity(s.doc()?.path.as_deref().ok_or_else(|| bad(REFRESH, "Save this document first"))?)?) } else { None };
        let book = s.book.as_ref().ok_or_else(no_book)?.clone();
        if book.documents.len() > MAX_BATCH_CHAPTERS {
            return Err(bad(REFRESH, "at most 4096 Book documents are supported"));
        }
        let book_identity = identity(&book.path)?;
        let book_bytes = crate::io::read_file(&book.path).map_err(EngineError::Other)?;
        let disk: Book = serde_json::from_slice(&book_bytes).map_err(|e| bad(REFRESH, e.to_string()))?;
        if value(&disk)? != value(&book)? {
            return Err(bad(REFRESH, "Book manifest changed on disk; reopen the Book and retry"));
        }
        let mut chapters_out = Vec::new();
        let mut by_identity = HashMap::new();
        let mut toc_identity = None;
        let mut total = 0u64;
        for (path, name) in chapters(&book)?.into_iter().zip(&book.documents) {
            let id = identity(&path)?;
            if by_identity.insert(id.clone(), chapters_out.len()).is_some() {
                return Err(bad(REFRESH, format!("duplicate Book chapter: {path}")));
            }
            let is_live = live_id.as_ref() == Some(&id);
            if writing && !is_live {
                writable_chapter(s, &path, REFRESH)?;
            }
            let len = crate::io::metadata(&path).map_err(|e| bad(REFRESH, e.to_string()))?.len();
            total = total.checked_add(len).ok_or_else(|| bad(REFRESH, "Book snapshot input is too large"))?;
            if total > INPUT_LIMIT {
                return Err(bad(REFRESH, "Book TOC snapshots support at most 128 MiB of source files"));
            }
            let bytes = crate::io::read_file(&path).map_err(EngineError::Other)?;
            if bytes.len() as u64 != len {
                return Err(bad(REFRESH, "Book source changed during loading; retry"));
            }
            // IDML remains read-only for refresh; it can still be a normal Book PDF input.
            let idml = craft_file_formats::detect(&path, &bytes) == Some(craft_file_formats::Format::Idml);
            // Rewriting an IDML package would replace it with native bytes; it stays a read-only PDF input.
            if idml && writing && !is_live {
                return Err(bad(REFRESH, format!("{path} is an IDML file and can't be rewritten. Save it in the native format first.")));
            }
            let mut doc = if idml { load(&path)? } else { super::super::file::from_bytes(&bytes)? };
            let original = value(&doc)?;
            if is_live {
                doc = candidate.as_ref().ok_or_else(|| bad(REFRESH, "live TOC candidate missing"))?.0.clone();
            }
            let (fonts, warnings) = if is_live {
                (s.doc()?.fonts.clone(), Vec::new())
            } else {
                let (fonts, _, warnings) = super::super::file::load_document_fonts(&mut doc, &path);
                (fonts, warnings)
            };
            if !warnings.is_empty() {
                return Err(bad(REFRESH, format!("cannot verify layout in {path}: {}", warnings.join("; "))));
            }
            one_book_toc(&doc, REFRESH)?;
            if book_toc(&doc).is_some() && toc_identity.replace(id.clone()).is_some() {
                return Err(bad(
                    REFRESH,
                    "multiple Entire Book tables of contents in one book are not supported; change the scope of the others to Current Document",
                ));
            }
            chapters_out.push(Chapter { name: name.clone(), path, identity: id, bytes, original, doc, _fonts: fonts });
        }
        let toc_identity = toc_identity
            .ok_or_else(|| bad(REFRESH, "configure and save an Entire Book TOC in a Book document first; Current Document TOCs are not converted"))?;
        let snapshot = Self {
            book,
            book_identity,
            book_bytes,
            chapters: chapters_out,
            by_identity,
            toc_identity,
            live,
            all: false,
            regenerated: HashMap::new(),
        };
        snapshot.verify(s)?;
        Ok(snapshot)
    }

    fn toc_index(&self) -> Result<usize> {
        self.by_identity.get(&self.toc_identity).copied().ok_or_else(|| bad(REFRESH, "TOC is not a member of this Book snapshot"))
    }
    pub(super) fn document(&self, index: usize) -> Result<&Document> {
        self.chapters.get(index).map(|c| &c.doc).ok_or_else(|| bad(REFRESH, "Book snapshot index is invalid"))
    }
    fn numbered(&mut self) -> Result<()> {
        let mut numbering = Numbering::new();
        for chapter in &mut self.chapters {
            numbering.apply(&mut chapter.doc)?;
        }
        Ok(())
    }
    /// The Entire Book table of contents of the TOC document.
    fn toc(&self) -> Result<&Toc> {
        book_toc(self.document(self.toc_index()?)?).ok_or_else(|| bad(REFRESH, "TOC definition missing"))
    }
    fn found(&self) -> Result<Vec<super::super::toc::Found>> {
        let toc = self.toc()?;
        let mut collector = super::super::toc::BookCollector::new(&toc.entries)?;
        for chapter in &self.chapters {
            collector.visit(&chapter.name, &chapter.doc)?;
        }
        collector.finish()
    }
    fn signature(&self) -> Result<Value> {
        let d = self.document(self.toc_index()?)?;
        let toc = self.toc()?;
        let story = d.story(toc.story).ok_or_else(|| bad(REFRESH, "TOC story is missing"))?;
        let cs = designcraft_compose::compose_story(d, toc.story, &Default::default());
        let mut normalized_story = value(story)?;
        if let Some(object) = normalized_story.as_object_mut() {
            object.remove("rev");
        }
        let state = json!({"version":1,"chapters":self.chapters.iter().map(|c|json!({
            "name":c.name,"pages":c.doc.page_count(),"labels":(0..c.doc.page_count()).map(|i|c.doc.page_name(i)).collect::<Vec<_>>(),
            "sections":c.doc.sections,"chapterLabel":c.doc.chapter_label()
        })).collect::<Vec<_>>(),"headings":self.found()?,"definition":toc,"story":normalized_story,"styles":d.styles,
        "frames":story.frames.iter().map(|id|json!({"item":d.item(*id),"page":d.page_of_item(*id),
            "layout":cs.frame(*id).map(|f|json!({"range":[f.range.start,f.range.end],"height":f.content_height,"lines":f.lines.len()}))})).collect::<Vec<_>>(),
        "overset":cs.overset_at});
        if serde_json::to_vec(&state).map_err(|e| bad(REFRESH, e.to_string()))?.len() > STATE_LIMIT {
            return Err(bad(REFRESH, "Book TOC semantic state exceeds the 4 MiB capacity"));
        }
        Ok(state)
    }
    fn pass(&mut self, prefs: &crate::Prefs) -> Result<(Value, bool)> {
        self.numbered()?;
        let found = self.found()?;
        let used = value(&found)?;
        let index = self.toc_index()?;
        let doc = self.document(index)?.clone();
        let toc = self.toc()?.clone();
        let others: Vec<Toc> = if self.all {
            doc.tocs.iter().filter(|t| t.scope == TocScope::CurrentDocument && doc.story(t.story).is_some()).cloned().collect()
        } else {
            Vec::new()
        };
        // Local bookmarks name physical pages, which the Book table can move even when only it is regenerated.
        let bookmarks = doc.tocs.iter().any(|t| t.create_bookmarks && t.scope == TocScope::CurrentDocument);
        let mut worker = Session::new();
        worker.prefs = prefs.clone();
        worker.add_document(crate::DocState::new(doc, None));
        let before = worker.active().map(|st| (st.uid, st.doc.clone(), st.selection.clone()));
        let regenerated = worker.edit(|d, _| {
            let mut regenerated = HashMap::new();
            for other in &others {
                regenerated.insert(other.story.0, super::super::toc::fill(d, other, None, None)?);
            }
            regenerated.insert(toc.story.0, super::super::toc::fill(d, &toc, None, Some(found))?);
            if bookmarks {
                super::super::toc::refresh_bookmarks(d);
            }
            Ok(regenerated)
        })?;
        self.regenerated = regenerated;
        let spec = crate::find_command("toc.update").ok_or_else(|| bad(REFRESH, "TOC layout command is unavailable"))?;
        worker.layout_after_edit(spec, before.as_ref());
        let result = (*worker.doc()?.doc).clone();
        let composed = designcraft_compose::compose_story(&result, toc.story, &Default::default());
        if composed.overset_at.is_some() {
            return Err(bad(
                REFRESH,
                "Book TOC does not fit its frames. Configure primary-story reflow or allocate more fixed space, then retry Refresh Table of Contents.",
            ));
        }
        self.chapters.get_mut(index).ok_or_else(|| bad(REFRESH, "TOC is not in the Book"))?.doc = result;
        self.numbered()?;
        let correspond = used == value(&self.found()?)?;
        Ok((self.signature()?, correspond))
    }
    pub(super) fn verify(&self, s: &Session) -> Result<()> {
        participants(s, self.live.as_ref().map(|l| l.uid))?;
        if let Some(live) = &self.live {
            let st = s.doc()?;
            if st.uid != live.uid
                || st.revision != live.revision
                || !Arc::ptr_eq(&st.doc, &live.original)
                || st.path.as_ref().is_none_or(|p| !identity(p).is_ok_and(|id| id == self.toc_identity))
            {
                return Err(bad(REFRESH, "Active TOC document changed during stabilization; retry"));
            }
            // The live model is what the batch is built from, so the file behind it must still be the one it was
            // opened or last saved from: unsaved edits are fine, another session's save is not.
            saved_file_unchanged(st).map_err(|e| bad(REFRESH, e.to_string()))?;
        }
        if identity(&self.book.path)? != self.book_identity || crate::io::read_file(&self.book.path).map_err(EngineError::Other)? != self.book_bytes {
            return Err(bad(REFRESH, "Book manifest changed during processing; reopen the Book and retry"));
        }
        for chapter in &self.chapters {
            if identity(&chapter.path)? != chapter.identity || crate::io::read_file(&chapter.path).map_err(EngineError::Other)? != chapter.bytes {
                return Err(bad(REFRESH, format!("Book source {} changed during processing; retry without overwriting it", chapter.path)));
            }
        }
        Ok(())
    }
    fn check_fresh(&mut self, s: &Session) -> Result<()> {
        if self.book.numbering_needs_update {
            return Err(bad(REFRESH, "Book order changed; refresh the Book TOC"));
        }
        let current = self.signature()?;
        if self.book.toc_state.as_ref() != Some(&current) {
            return Err(bad(REFRESH, "Book sources, TOC definition or generated content changed, or this TOC has not been refreshed"));
        }
        let originals = self.chapters.iter().map(|c| c.doc.clone()).collect::<Vec<_>>();
        let checked = self.pass(&s.prefs);
        for (chapter, doc) in self.chapters.iter_mut().zip(originals) {
            chapter.doc = doc;
        }
        let (expected, correspond) = checked?;
        if !correspond || current != expected {
            return Err(bad(REFRESH, "stored Book TOC no longer matches final layout and labels"));
        }
        self.verify(s)
    }
}

/// Whether the file behind `st` still holds what it was opened from or last saved as.
fn saved_file_unchanged(st: &crate::DocState) -> Result<()> {
    let path = st.path.as_deref().ok_or_else(|| bad(REFRESH, "Save this document first"))?;
    let version =
        st.disk_version.as_ref().ok_or_else(|| bad(REFRESH, format!("{path} has no verified disk version; reopen it or Save As, then retry")))?;
    version.check_unchanged(path)
}

/// Whether the saved file, read back, still holds the Entire Book table of contents: a format that can't (IDML) would
/// have its table reloaded as a Current Document one.
fn saved_file_holds_book_toc(st: &crate::DocState) -> Result<()> {
    let path = st.path.as_deref().ok_or_else(|| bad(REFRESH, "Save this document first"))?;
    let bytes = crate::io::read_file(path).map_err(EngineError::Other)?;
    if book_toc(&super::super::file::from_bytes(&bytes)?).is_none() {
        return Err(bad(REFRESH, "the saved file does not hold the Entire Book Table of Contents"));
    }
    Ok(())
}

fn value(v: &impl Serialize) -> Result<Value> {
    serde_json::to_value(v).map_err(|e| bad(REFRESH, e.to_string()))
}

/// A finite signature budget; equality alone is insufficient without final-source correspondence.
struct Confirmation {
    previous: Option<Value>,
    passes: usize,
}
impl Confirmation {
    fn observe(&mut self, state: Value, correspond: bool) -> Result<bool> {
        self.passes += 1;
        let equal = self.previous.as_ref() == Some(&state);
        self.previous = Some(state);
        if equal && correspond {
            return Ok(true);
        }
        if self.passes >= PASSES {
            return Err(bad(
                REFRESH,
                "Book TOC did not stabilize within four passes. Reserve more TOC space or simplify its layout, then retry; no chapter files were changed.",
            ));
        }
        Ok(false)
    }
}

struct Prepared {
    snapshot: Snapshot,
    state: Value,
    history: Vec<Value>,
}
impl Prepared {
    fn new(s: &Session) -> Result<Self> {
        Self::from_snapshot(s, Snapshot::load(s, true)?)
    }
    fn from_snapshot(s: &Session, mut snapshot: Snapshot) -> Result<Self> {
        let mut confirmation = Confirmation { previous: None, passes: 0 };
        let mut history = Vec::new();
        for pass in 1..=PASSES {
            let (state, correspond) = snapshot.pass(&s.prefs)?;
            let same = confirmation.previous.as_ref() == Some(&state);
            history.push(
                json!({"pass":pass,"tocPages":snapshot.document(snapshot.toc_index()?)?.page_count(),"labelsAgree":correspond,"stateUnchanged":same}),
            );
            if confirmation.observe(state.clone(), correspond)? {
                return Ok(Self { snapshot, state, history });
            }
        }
        Err(bad(REFRESH, "Book TOC confirmation budget exhausted"))
    }
    fn commit(self, s: &mut Session) -> Result<Value> {
        let snapshot = self.snapshot;
        let mut batch = ChapterBatch::new(snapshot.chapters.len(), REFRESH)?;
        let mut affected = Vec::new();
        for chapter in &snapshot.chapters {
            if snapshot.live.is_some() && chapter.identity == snapshot.toc_identity {
                continue;
            }
            writable_chapter(s, &chapter.path, REFRESH)?;
            if value(&chapter.doc)? != chapter.original {
                batch.stage(&chapter.path, &chapter.doc, <sha2::Sha256 as sha2::Digest>::digest(&chapter.bytes).into())?;
                affected.push(chapter.path.clone());
            }
        }
        // Final preflight happens after serialization/staging, before any Book/chapter mutation.
        snapshot.verify(s)?;
        let mut book = snapshot.book.clone();
        book.toc_state = None;
        // A write that fails partway leaves some chapters renumbered, so the numbering is owed from here on; only the
        // final manifest, written once every chapter is saved, says otherwise.
        book.numbering_needs_update = true;
        // Against the manifest this snapshot verified, so a style source another session saved since is kept.
        book.on_disk = save_unless_changed(&book, &snapshot.book_bytes)?;
        let invalidated = book.on_disk.clone();
        s.book = Some(book.clone());
        batch.commit_with(|path, staged, _| {
            let chapter = snapshot
                .chapters
                .iter()
                .find(|c| std::path::Path::new(&c.path) == path)
                .ok_or_else(|| std::io::Error::other("chapter missing from verified snapshot"))?;
            crate::io::replace_checked(path, staged, || {
                if identity(&chapter.path).map_err(|e| e.to_string())? != chapter.identity || crate::io::read_file(path)? != chapter.bytes {
                    return Err("Book source changed during commit; retry".to_string());
                }
                Ok(())
            })
        })?;
        let finalized = (|| -> Result<()> {
            // Recheck unchanged inputs and the saved candidate models before recording freshness.
            for chapter in &snapshot.chapters {
                if identity(&chapter.path)? != chapter.identity {
                    return Err(bad(REFRESH, "Book source identity changed during final commit; freshness was not recorded"));
                }
                let current = crate::io::read_file(&chapter.path).map_err(EngineError::Other)?;
                let unchanged = (snapshot.live.is_some() && chapter.identity == snapshot.toc_identity) || chapter.original == value(&chapter.doc)?;
                let matches =
                    if unchanged { current == chapter.bytes } else { value(&super::super::file::from_bytes(&current)?)? == value(&chapter.doc)? };
                if !matches {
                    return Err(bad(REFRESH, "Book source changed during final commit; freshness was not recorded. Retry."));
                }
            }
            if identity(&book.path)? != snapshot.book_identity {
                return Err(bad(
                    REFRESH,
                    "Book manifest changed during final commit; chapters were saved but freshness was not recorded. Reopen the Book and retry.",
                ));
            }
            book.numbering_needs_update = snapshot.live.is_some();
            book.toc_state = if snapshot.live.is_none() { Some(self.state.clone()) } else { None };
            // Against the bytes this command wrote above, not a later read, so a manifest another session saved in
            // between is not overwritten.
            book.on_disk = save_unless_changed(&book, &invalidated).map_err(|e| {
                bad(REFRESH, format!("Book manifest changed during final commit; chapters were saved but freshness was not recorded. Reopen the Book and retry. ({e})"))
            })?;
            Ok(())
        })();
        finalized.map_err(|e| {
            EngineError::Other(format!("{REFRESH}: finalization failed: {e}; completed chapter paths: {affected:?}; freshness was not recorded"))
        })?;
        s.book = Some(book);
        let live_result = snapshot.live.is_some();
        if let Some(live) = &snapshot.live {
            let document = snapshot.document(snapshot.toc_index()?)?.clone();
            s.edit(|d, selection| {
                *d = document;
                *selection = live.selection.clone();
                Ok(())
            })?;
            s.pending_book_toc = Some(PendingToc { uid: live.uid, book_identity: snapshot.book_identity.clone(), state: self.state });
        }
        let toc_doc = if live_result { s.doc()?.doc.clone() } else { Arc::new(snapshot.document(snapshot.toc_index()?)?.clone()) };
        let toc = book_toc(&toc_doc).ok_or_else(|| bad(REFRESH, "TOC definition missing"))?;
        let mut regenerated = snapshot.regenerated.clone();
        regenerated.insert(toc.story.0, snapshot.found()?.len());
        // The `toc.update` shape, in document order: the Book table and the tables regenerated with it.
        let tocs: Vec<Value> =
            toc_doc.tocs.iter().filter_map(|t| regenerated.get(&t.story.0).map(|n| json!({"story": t.story.0, "entries": n}))).collect();
        let first = tocs.first().cloned().ok_or_else(|| bad(REFRESH, "TOC definition missing"))?;
        Ok(json!({"story":first["story"],"entries":first["entries"],"tocs":tocs,"passes":self.history.len(),"fresh":!live_result,
            "pendingSave":live_result,"history":self.history}))
    }
}

pub(super) fn active(s: &mut Session, params: Option<&Value>, consent: &Value, all: bool) -> Result<Value> {
    outside_consent(s, if params.is_some() { "toc.generate" } else { "toc.update" }, consent)?;
    let st = s.doc()?;
    // A preview runs the command with the interaction still open, and cancelling it restores only this document, not
    // the chapter files the command would renumber.
    if st.interaction.is_some() {
        return Err(bad(REFRESH, "Finish or cancel the current interaction before generating or updating an Entire Book Table of Contents."));
    }
    let Some(path) = st.path.as_ref() else {
        return Err(bad(REFRESH, "Save this document before creating an Entire Book Table of Contents."));
    };
    identity(path).map_err(|e| bad(REFRESH, format!("Can't find this document's file to create an Entire Book Table of Contents: {e}")))?;
    // An IDML file reloads its table as a Current Document one, so freshness could never describe it.
    if st.path.as_deref().is_some_and(|p| p.to_lowercase().ends_with(".idml")) {
        return Err(bad(REFRESH, "An IDML chapter can't hold the Entire Book Table of Contents. Save the chapter in the native format first."));
    }
    let mut worker = Session::new();
    worker.add_document(crate::DocState::new((*st.doc).clone(), None));
    worker.doc_mut()?.selection = st.selection.clone();
    if let Some(params) = params {
        super::super::toc::configure_book(&mut worker, params)?;
    }
    let candidate = ((*worker.doc()?.doc).clone(), worker.doc()?.selection.clone());
    let mut snapshot = Snapshot::load_with(s, true, Some(candidate))?;
    snapshot.all = all;
    if snapshot.live.is_none()
        || identity(s.doc()?.path.as_deref().ok_or_else(|| bad(REFRESH, "Save this document first"))?)? != snapshot.toc_identity
    {
        return Err(bad(REFRESH, "The active document must contain the Entire Book Table of Contents"));
    }
    Prepared::from_snapshot(s, snapshot)?.commit(s)
}

/// Publish the pending confirmation of the saved TOC document. A failure here comes after the
/// document was written, so it is a warning for the save's result, not an error.
pub(super) fn finish_save(s: &mut Session) -> Option<String> {
    let pending = s.pending_book_toc.as_ref()?;
    if s.active().is_none_or(|st| st.uid != pending.uid || st.is_dirty()) {
        return None;
    }
    let book = s.book.as_ref()?;
    match identity(&book.path) {
        Ok(id) if id != pending.book_identity => return None,
        Ok(_) => {}
        Err(e) => return Some(saved_toc_error(e).to_string()),
    }
    let expected = pending.state.clone();
    let st = s.active()?;
    // What Save wrote is what the freshness describes: the file must hold the bytes Save recorded. The editor's model
    // can differ from the saved file in what Save leaves out (an unused image), so the two are not compared.
    let saved = saved_file_unchanged(st).and_then(|()| saved_file_holds_book_toc(st));
    let snapshot = match Snapshot::load_with(s, false, Some(((*st.doc).clone(), st.selection.clone()))) {
        Ok(snapshot) => snapshot,
        // The pending confirmation stays, so closing what blocks the snapshot and saving again can publish it.
        Err(e) => return Some(saved_toc_error(e).to_string()),
    };
    let published = (|| -> Result<()> {
        // Undo, later edits or changed sources must not publish the old pending confirmation.
        let index = snapshot.toc_index().map_err(saved_toc_error)?;
        snapshot.chapters.get(index).ok_or_else(|| saved_toc_error(bad("file.save", "TOC snapshot missing")))?;
        saved
            .map_err(|e| saved_toc_error(bad("file.save", format!("Saved TOC file changed before Book freshness could be recorded; retry. {e}"))))?;
        if snapshot.signature().map_err(saved_toc_error)? != expected {
            // The saved document is not the confirmed one; that confirmation can never be published.
            s.pending_book_toc = None;
            return Err(saved_toc_error(bad(
                "file.save",
                "the saved Table of Contents no longer matches what was confirmed; update or refresh it again",
            )));
        }
        publish_saved_toc(s, snapshot, expected)?;
        s.pending_book_toc = None;
        Ok(())
    })();
    published.err().map(|e| e.to_string())
}

fn saved_toc_error(error: EngineError) -> EngineError {
    bad("file.save", format!("Document saved, but Book TOC freshness was not recorded: {error}"))
}

/// Recheck the saved snapshot immediately before publishing its freshness checkpoint.
fn publish_saved_toc(s: &mut Session, snapshot: Snapshot, expected: Value) -> Result<()> {
    snapshot.verify(s).map_err(saved_toc_error)?;
    let manifest = snapshot.book_bytes;
    let mut book = snapshot.book;
    book.numbering_needs_update = false;
    book.toc_state = Some(expected);
    book.on_disk = save_unless_changed(&book, &manifest).map_err(saved_toc_error)?;
    s.book = Some(book);
    Ok(())
}

pub(super) fn refresh(s: &mut Session, p: &Value) -> Result<Value> {
    outside_consent(s, REFRESH, p)?;
    Prepared::new(s)?.commit(s)
}

/// `check` false answers only whether the Book has an Entire Book table, without the check of
/// its sources and layout (no `fresh` then).
pub(super) fn freshness(s: &Session, check: bool) -> Value {
    match configured(s) {
        Ok(false) => json!({"configured":false,"fresh":true}),
        Ok(true) if !check => json!({"configured":true}),
        // Whether there is an Entire Book table is not known: a chapter can't be read, or the Book is over a limit.
        Err(e) => {
            json!({"configured":false,"fresh":false,"reason":format!("The Book could not be checked for an Entire Book Table of Contents: {e}")})
        }
        Ok(true) => match Snapshot::load(s, false).and_then(|mut snapshot| snapshot.check_fresh(s)) {
            Ok(()) => json!({"configured":true,"fresh":true}),
            Err(e) => json!({"configured":true,"fresh":false,"reason":e.to_string()}),
        },
    }
}
/// The checked Book snapshot an export reads every chapter from, for a Book with an Entire Book
/// table of contents.
pub(super) fn export_snapshot(s: &Session) -> Result<Snapshot> {
    let mut snapshot = Snapshot::load(s, false).map_err(|e| bad("book.exportPdf", format!("{STALE} {e}")))?;
    snapshot.check_fresh(s).map_err(|e| bad("book.exportPdf", format!("{STALE} {e}")))?;
    Ok(snapshot)
}

/// Forget the pending confirmation when it belongs to the document `uid`.
pub(super) fn discard_pending(s: &mut Session, uid: u64) {
    if s.pending_book_toc.as_ref().is_some_and(|pending| pending.uid == uid) {
        s.pending_book_toc = None;
    }
}

/// Why Entire Book TOC work waits on Update Numbering: the TOC document's own pending save,
/// when that is all that is left, else `None`.
pub(super) fn pending_save(s: &Session) -> Option<String> {
    let pending = s.pending_book_toc.as_ref()?;
    // Saving that document can't clear the numbering of another Book.
    if s.book.as_ref().and_then(|b| identity(&b.path).ok()).is_none_or(|id| id != pending.book_identity) {
        return None;
    }
    let st = s.docs.iter().find(|st| st.uid == pending.uid)?;
    let name = st.path.as_deref().map_or_else(|| st.doc.title.clone(), |p| p.to_string());
    Some(format!("Save {name}, which holds the Entire Book table of contents; the Book records its numbering when that document is saved"))
}

#[cfg(test)]
#[path = "toc_tests.rs"]
mod tests;
