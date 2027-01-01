//! Preflight Book: checks the documents of the open book one after another, keeps what was found
//! for each of them while the book is open, and tells when a result no longer holds.
//!
//! [`begin`] takes what the check needs out of the session, so a [`BookRun`] can go on on another
//! thread; [`store`] and [`finish`] put its results in the book that is still open. `book.preflight`
//! does all of it at once.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use designcraft_compose::Cache;
use designcraft_doc::presets::same_name;
use designcraft_doc::{Document, UserDictionaries};
use serde_json::{Value, json};

use super::{Book, MAX_BATCH_CHAPTERS, MemberStatus, chapter, load_in, member_name, member_status, no_book, real_location, regular_file, targets};
use crate::cmd::preflight::report::{Format, Found, Part, Report, profile_fact, scope_facts, utc};
use crate::cmd::preflight::{
    DocPreflight, Gate, Issue, Kept, PreflightPrefs, Profiles, Resolved, Scope, counts, full_check_with, in_window, profile_json, scope_params,
};
use crate::cmd::{LinkListChecks, bad};
use crate::disk_version::FileStamp;
use crate::file_access::AutomationRoots;
use crate::preflight_profile::PreflightProfile;
use crate::presets::PresetKind;
use crate::{DocState, EngineError, FontScope, Result, Session};

const CMD: &str = "book.preflight";
/// Why a result no longer holds.
const CHANGED: &str = "changed since it was checked";
/// Why a document of a stopped run has no result.
const STOPPED: &str = "the preflight was stopped before this document";
/// Documents a refusal names before "and N more".
const NAMED: usize = 10;

/// What the file system says of a member's file.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum OnDisk {
    Is(FileStamp),
    Gone,
    /// This session may not look at it, and why.
    Refused(String),
}

impl OnDisk {
    fn of(path: &str) -> Self {
        match crate::file_access::check_read(path) {
            Err(why) => OnDisk::Refused(format!("{path}: {why}")),
            Ok(()) => FileStamp::of(path).map_or(OnDisk::Gone, OnDisk::Is),
        }
    }

    /// [`OnDisk::of`] from what `book.list` found already.
    pub(super) fn probed(status: &MemberStatus, stamp: Option<FileStamp>) -> Self {
        match (status, stamp) {
            (MemberStatus::Refused(why), _) => OnDisk::Refused(why.clone()),
            (_, Some(stamp)) => OnDisk::Is(stamp),
            (_, None) => OnDisk::Gone,
        }
    }
}

/// The names of what a document holds. A result is about the content it was made from, so it holds
/// for a member while the member's content has one of the same names, however it changed hands:
/// opened, closed, saved, saved elsewhere, moved in the book.
#[derive(Clone, Debug, PartialEq)]
struct Content {
    /// A state of an open document: its uid and revision.
    window: Option<(u64, u64)>,
    /// A version of the file. An open document has the name of the version it was read from or saved
    /// as, and only without unsaved changes; what the file holds by now is another matter.
    file: Option<OnDisk>,
}

impl Content {
    fn open(st: &DocState) -> Self {
        Content { window: Some((st.uid, st.revision)), file: st.saved_stamp.filter(|_| !st.is_dirty()).map(OnDisk::Is) }
    }

    fn closed(file: OnDisk) -> Self {
        Content { window: None, file: Some(file) }
    }

    /// In the window that was checked only its state counts: a saved document's text can be composed
    /// anew without an edit, when a linked image has loaded or the colour settings change.
    fn is(&self, now: &Content) -> bool {
        match (self.window, now.window) {
            (Some(was), Some(is)) if was.0 == is.0 => was == is,
            _ => self.file.is_some() && self.file == now.file,
        }
    }
}

/// What was found in one document.
#[derive(Clone, Debug)]
pub struct Checked {
    /// The document's place in the run.
    at: usize,
    /// What was looked at; `None`: nothing, so no change can make the reason in `found` untrue.
    content: Option<Content>,
    /// It was checked as it was open.
    live: bool,
    /// The errors and warnings, or why the document was not checked.
    found: std::result::Result<(usize, usize), String>,
    profile: Option<Resolved>,
    kept: Kept,
}

impl Checked {
    fn not_yet(at: usize, why: &str) -> Self {
        Checked { at, content: None, live: false, found: Err(why.to_owned()), profile: None, kept: Kept::default() }
    }
}

/// The book's latest preflight.
#[derive(Clone, Debug)]
pub struct BookPreflight {
    run: u64,
    /// The profile every document is checked with; `None`: each one's own.
    profile: Option<Resolved>,
    scope: Scope,
    /// The files to check, each as the book names it, with its place in `results`. A file the book
    /// has under two names has one place.
    files: HashMap<String, usize>,
    /// In book order; `None` until the document is checked.
    results: Vec<Option<Checked>>,
    /// The run writes a report when it has checked the last document.
    report: bool,
    /// When it ended, in seconds after 1970; `None` while it runs.
    finished: Option<i64>,
    stopped: bool,
}

impl BookPreflight {
    fn of(&self, file: &str) -> Option<&Checked> {
        self.results.get(*self.files.get(file)?)?.as_ref()
    }
}

/// The document of a member that is open in the session, as it was when the run began.
struct OpenMember {
    doc: Arc<Document>,
    path: Option<String>,
    cache: Arc<Cache>,
    /// Keeps the document's own fonts loaded should it be closed during the run.
    _fonts: Option<Arc<FontScope>>,
    content: Content,
    profile: Resolved,
}

struct Member {
    file: String,
    /// The name the Book panel shows.
    name: String,
    /// Why the stored path names no file that can be read.
    refused: Option<String>,
    open: Option<OpenMember>,
}

/// The report a run writes, and what it has to say so far.
struct ReportFile {
    format: Format,
    path: Option<String>,
    /// The book's file.
    book: String,
    /// How many documents the book has.
    documents: usize,
    /// Pages are named by their position, not by their section's numbers.
    absolute_pages: bool,
    parts: Vec<Part>,
    /// Documents checked, those with errors, errors, warnings.
    tally: [usize; 4],
}

/// A preflight of the open book's documents, one [`BookRun::check_next`] at a time. It holds one
/// closed document at most.
pub struct BookRun {
    id: u64,
    profile: Option<Resolved>,
    scope: Scope,
    profiles: Profiles,
    dictionaries: Arc<UserDictionaries>,
    roots: Option<Arc<AutomationRoots>>,
    links: LinkListChecks,
    members: Vec<Member>,
    /// [`BookPreflight::files`], until the run is registered.
    files: HashMap<String, usize>,
    next: usize,
    report: Option<ReportFile>,
}

impl BookRun {
    /// Names the run for [`store`] and [`finish`].
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn len(&self) -> usize {
        self.members.len()
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// The document [`BookRun::check_next`] checks: its place in the run, from 0, and name.
    pub fn upcoming(&self) -> Option<(usize, &str)> {
        self.members.get(self.next).map(|m| (self.next, m.name.as_str()))
    }

    /// Checks the next document; `None` after the last. One that can't be checked is a result too.
    pub fn check_next(&mut self) -> Option<Checked> {
        let at = self.next;
        let member = self.members.get(at)?;
        self.next += 1;
        let (one, scope, profiles, links) = (self.profile.as_ref(), self.scope, &self.profiles, &mut self.links);
        let dictionaries = &self.dictionaries;
        // The issues themselves are kept for the report only.
        let absolute = self.report.as_ref().map(|r| r.absolute_pages);
        let mut listed = None;
        let mut list = |d: &Document, issues: Vec<Issue>| {
            let n = counts(&issues);
            if let Some(absolute) = absolute {
                let page_name = |page: usize| if absolute { (page + 1).to_string() } else { d.page_name(page) };
                listed = Some(Found::new(d, issues, true, page_name));
            }
            n
        };
        let mut out = Checked::not_yet(at, "");
        out.found = crate::file_access::confine(self.roots.as_ref(), || {
            if let Some(why) = &member.refused {
                return Err(why.clone());
            }
            match &member.open {
                Some(open) => {
                    out.live = true;
                    out.content = Some(open.content.clone());
                }
                // Looked at before the file is read: one that changes meanwhile no longer matches its result.
                None => match OnDisk::of(&member.file) {
                    OnDisk::Refused(why) => return Err(why),
                    now => out.content = Some(Content::closed(now)),
                },
            }
            let checked = catch_unwind(AssertUnwindSafe(|| match &member.open {
                Some(open) => {
                    out.kept = Kept::of(&open.doc);
                    let used = one.unwrap_or(&open.profile);
                    out.profile = Some(used.clone());
                    // Reads the window's compositions and never changes them.
                    let cache = Cache::over(Arc::clone(&open.cache));
                    let path = open.path.as_deref().map(Path::new);
                    full_check_with(&open.doc, &cache, path, &used.profile, scope, links)
                        .map(|issues| list(&open.doc, issues))
                        .map_err(|e| e.to_string())
                }
                None => {
                    let (d, _fonts) = read_member(&member.file, dictionaries)?;
                    out.kept = Kept::of(&d);
                    let used = one.cloned().unwrap_or_else(|| profiles.opening(&out.kept));
                    let found = full_check_with(&d, &Cache::new(), Some(Path::new(&member.file)), &used.profile, scope, links);
                    out.profile = Some(used);
                    found.map(|issues| list(&d, issues)).map_err(|e| e.to_string())
                }
            }));
            match checked {
                Ok(found) => found,
                Err(payload) => Err(format!("internal error: {}", crate::guard::panic_message(payload.as_ref()))),
            }
        });
        if let Some(report) = &mut self.report {
            report.add(member, &out, listed);
        }
        Some(out)
    }

    /// Writes the report on what was checked, when one was asked for: `{path, bytes}`, or
    /// `{base64, fileName}` without a path. Documents the run did not reach are in it as such.
    pub fn write_report(&mut self) -> Option<Result<Value>> {
        let mut file = self.report.take()?;
        let left = self.members.get(self.next..).unwrap_or_default();
        for member in left {
            file.parts.push(Part { heading: Some(member.name.clone()), facts: vec![fact("Not checked", STOPPED)], found: None });
        }
        let stopped = left.first().map(|m| m.name.as_str());
        let report = file.report(self.members.len(), self.profile.as_ref(), self.scope, stopped);
        Some(crate::file_access::confine(self.roots.as_ref(), || {
            let bytes = report.bytes(file.format)?;
            match &file.path {
                Some(path) => {
                    crate::io::write_file(path, &bytes).map_err(EngineError::Other)?;
                    Ok(json!({"path": path, "bytes": bytes.len()}))
                }
                None => {
                    let name = format!("{} preflight.{}", stem(&file.book), file.format.id());
                    Ok(json!({"base64": crate::cmd::base64_encode(&bytes), "fileName": name}))
                }
            }
        }))
    }
}

fn fact(name: &str, value: impl Into<String>) -> (String, String) {
    (name.to_owned(), value.into())
}

/// The name of the file at `path` without its extension.
fn stem(path: &str) -> String {
    Path::new(path).file_stem().map_or_else(|| "Book".to_owned(), |name| name.to_string_lossy().into_owned())
}

impl ReportFile {
    /// The `report` of `p`, for a report on the open book `b`. A report never takes the place of
    /// the book or one of its documents.
    fn read(s: &Session, b: &Book, p: &Value) -> Result<Option<Self>> {
        let given = match p.get("report") {
            None | Some(Value::Null) => return Ok(None),
            Some(Value::Object(given)) => given,
            Some(_) => return Err(bad(CMD, "`report` is an object: {format?: txt|pdf, path?}")),
        };
        let path = match given.get("path") {
            None | Some(Value::Null) => None,
            Some(Value::String(path)) if !path.is_empty() => Some(path.clone()),
            Some(_) => return Err(bad(CMD, "`report.path` is a file path")),
        };
        let format = match given.get("format") {
            None | Some(Value::Null) => {
                let extension = path.as_deref().and_then(|path| Path::new(path).extension()).and_then(|e| e.to_str());
                extension.and_then(|e| Format::from_id(&e.to_ascii_lowercase())).unwrap_or(Format::Text)
            }
            Some(v) => v.as_str().and_then(Format::from_id).ok_or_else(|| bad(CMD, "`report.format`: txt or pdf"))?,
        };
        if let Some(path) = &path {
            crate::file_access::check_write(path).map_err(EngineError::Other)?;
            let target = real_location(Path::new(path));
            let mut taken = b.documents.iter().filter_map(|stored| chapter(b, stored).ok()).chain([b.path.clone()]);
            if taken.any(|file| real_location(Path::new(&file)) == target) {
                return Err(bad(CMD, format!("{path} belongs to the book; choose another name for the report")));
            }
        }
        Ok(Some(ReportFile {
            format,
            path,
            book: b.path.clone(),
            documents: b.documents.len(),
            absolute_pages: s.prefs.absolute_page_numbers,
            parts: Vec::new(),
            tally: [0; 4],
        }))
    }

    fn add(&mut self, member: &Member, checked: &Checked, found: Option<Found>) {
        let mut facts = vec![fact("File", member.file.as_str())];
        if let Some(used) = &checked.profile {
            facts.push(fact("Profile", profile_fact(used)));
        }
        if checked.live {
            facts.push(fact("Checked", "as it is open, with its unsaved changes"));
        }
        match &checked.found {
            Ok((errors, warnings)) => {
                facts.push(fact("Errors", errors.to_string()));
                facts.push(fact("Warnings", warnings.to_string()));
                self.tally[0] += 1;
                self.tally[1] += usize::from(*errors > 0);
                self.tally[2] += errors;
                self.tally[3] += warnings;
            }
            Err(why) => facts.push(fact("Not checked", why.as_str())),
        }
        let found = found.filter(|_| checked.found.is_ok());
        self.parts.push(Part { heading: Some(member.name.clone()), facts, found });
    }

    /// The report on `asked` documents. `stopped`: the first document a stopped run did not reach.
    fn report(&mut self, asked: usize, profile: Option<&Resolved>, scope: Scope, stopped: Option<&str>) -> Report {
        let mut facts = vec![
            fact("Book", self.book.as_str()),
            fact("Documents", if asked < self.documents { format!("{asked} of {}", self.documents) } else { "all".to_owned() }),
            fact("Profile", profile.map_or_else(|| "each document's own".to_owned(), profile_fact)),
        ];
        facts.extend(utc(designcraft_doc::vars::now()).map(|time| fact("Checked", time)));
        facts.extend(stopped.map(|name| fact("Stopped", format!("before {name}"))));
        facts.extend(scope_facts(scope, None));
        let [checked, faulty, errors, warnings] = self.tally;
        let statistics = [
            ("Documents checked", checked),
            ("Documents not checked", asked.saturating_sub(checked)),
            ("Documents with errors", faulty),
            ("Errors", errors),
            ("Warnings", warnings),
        ];
        Report {
            title: format!("Preflight report: {}", stem(&self.book)),
            facts,
            statistics: statistics.map(|(name, n)| fact(name, n.to_string())).to_vec(),
            parts: std::mem::take(&mut self.parts),
        }
    }
}

/// The document in the member file at `path` as it is once open, with its own fonts, but not
/// opened: linked files are found from the file's folder, and text is set with `dictionaries`.
fn read_member(path: &str, dictionaries: &Arc<UserDictionaries>) -> std::result::Result<(Document, Option<Arc<FontScope>>), String> {
    regular_file(path).map_err(|status| status.error().unwrap_or_default().to_owned())?;
    let fonts = crate::cmd::file::document_fonts(path).0;
    let scope = fonts.as_ref().map_or(0, |scope| scope.0);
    let mut d = load_in(path, scope).map_err(|e| e.to_string())?;
    d.font_scope = scope;
    d.dictionaries = Arc::clone(dictionaries);
    let file = Some(Path::new(path));
    crate::cmd::interchange::resolve_packaged_links(&mut d, file);
    crate::cmd::native_links::resolve(&mut d, file, false);
    crate::colormgmt::register_unrecorded(&d);
    crate::cmd::alpha_wrap::sync(&mut d);
    if d.has_anchored_items() {
        d.fix_anchored_text_frames();
    }
    Ok((d, fonts))
}

/// Where the file at `path` is, or was when it is gone, with links resolved. `None` when this session
/// may not look at it.
pub(super) fn location(path: &str) -> Option<PathBuf> {
    crate::file_access::check_read(path).ok()?;
    Some(real_location(Path::new(path)))
}

/// The session's open documents by the [`location`] of their files; the first one for a file open
/// twice.
pub(super) fn open_documents(s: &Session) -> HashMap<PathBuf, &DocState> {
    s.documents().iter().rev().filter_map(|st| Some((location(st.path.as_deref()?)?, st))).collect()
}

/// Starts `book.preflight` with parameters `p`: refuses what can't run, then makes it the book's
/// latest preflight, with no results yet.
///
/// A run that writes a report is never replaced: whoever asked for the report would not get it.
pub fn begin(s: &mut Session, p: &Value) -> Result<BookRun> {
    let documents = targets(s.book.as_ref().ok_or_else(no_book)?, p, CMD)?;
    let profiles = Profiles::of(s);
    let own = match p.get("useEmbedded") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(CMD, "`useEmbedded`: true or false"))?,
    };
    let profile = match p.get("profile") {
        _ if own => None,
        None | Some(Value::Null) => Some(profiles.working()),
        Some(Value::String(name)) => Some(profiles.named(CMD, name)?),
        Some(_) => return Err(bad(CMD, "`profile` is a profile's name")),
    };
    let scope = scope_params(CMD, p, s.prefs.preflight.scope())?;
    let report = ReportFile::read(s, s.book.as_ref().ok_or_else(no_book)?, p)?;
    if going_on(s).is_some_and(|r| r.report) {
        return Err(EngineError::Other(
            "a preflight of this book that writes a report is running; wait for it, or cancel it in the Book panel".into(),
        ));
    }
    let mut run = start(s, CMD, &documents, profile, scope, profiles, true)?;
    run.report = report;
    register(s, &mut run);
    Ok(run)
}

/// The book's preflight that has not ended.
fn going_on(s: &Session) -> Option<&BookPreflight> {
    s.book.as_ref()?.preflight.as_deref().filter(|r| r.finished.is_none())
}

/// Makes `run` the book's latest preflight, with no results yet.
fn register(s: &mut Session, run: &mut BookRun) {
    let record = BookPreflight {
        run: run.id,
        profile: run.profile.clone(),
        scope: run.scope,
        files: std::mem::take(&mut run.files),
        results: run.members.iter().map(|_| None).collect(),
        report: run.report.is_some(),
        finished: None,
        stopped: false,
    };
    if let Some(b) = s.book.as_mut() {
        b.preflight = Some(Arc::new(record));
    }
}

/// A run over `documents`. `live`: a member open in the session is checked as it is there, not as
/// its file is.
fn start(s: &Session, cmd: &str, documents: &[usize], profile: Option<Resolved>, scope: Scope, profiles: Profiles, live: bool) -> Result<BookRun> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let b = s.book.as_ref().ok_or_else(no_book)?;
    if documents.is_empty() {
        return Err(bad(cmd, "the book has no documents"));
    }
    if documents.len() > MAX_BATCH_CHAPTERS {
        return Err(bad(cmd, format!("a book preflight checks at most {MAX_BATCH_CHAPTERS} documents")));
    }
    let open = if live { open_documents(s) } else { HashMap::new() };
    // A file the book lists twice, under one name or two, is checked once.
    let mut places = HashMap::new();
    let mut files = HashMap::with_capacity(documents.len());
    let mut members = Vec::with_capacity(documents.len());
    for stored in documents.iter().filter_map(|i| b.documents.get(*i)) {
        let (file, refused) = match chapter(b, stored) {
            Ok(file) => (file, None),
            Err(why) => (stored.clone(), Some(why.to_string())),
        };
        // A refused path is not looked up.
        let id = if refused.is_none() { location(&file) } else { None };
        let window = id.as_ref().and_then(|id| open.get(id));
        let open = window.map(|st| OpenMember {
            doc: Arc::clone(&st.doc),
            path: st.path.clone(),
            cache: Arc::clone(&s.cache),
            _fonts: st.fonts.clone(),
            content: Content::open(st),
            profile: in_window(s, st),
        });
        let at = *places.entry(id.unwrap_or_else(|| PathBuf::from(&file))).or_insert(members.len());
        files.insert(file.clone(), at);
        if at == members.len() {
            members.push(Member { name: member_name(stored).to_owned(), file, refused, open });
        }
    }
    Ok(BookRun {
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        profile,
        scope,
        profiles,
        dictionaries: Arc::clone(s.user_dictionaries()),
        roots: crate::file_access::current(),
        links: LinkListChecks::default(),
        members,
        files,
        next: 0,
        report: None,
    })
}

/// The record of run `run`, unless its book was closed or another run began.
fn record(s: &mut Session, run: u64) -> Option<&mut BookPreflight> {
    s.book.as_mut()?.preflight.as_mut().filter(|r| r.run == run).map(Arc::make_mut)
}

/// Keeps a result of run `run`. False when nothing waits for it any more: its book was closed or
/// another run began.
pub fn store(s: &mut Session, run: u64, checked: Checked) -> bool {
    let Some(record) = record(s, run) else { return false };
    let Some(place) = record.results.get_mut(checked.at) else { return false };
    *place = Some(checked);
    true
}

/// Ends run `run`. The documents it did not reach are not known.
pub fn finish(s: &mut Session, run: u64) {
    let Some(record) = record(s, run) else { return };
    for (at, place) in record.results.iter_mut().enumerate().filter(|(_, place)| place.is_none()) {
        *place = Some(Checked::not_yet(at, STOPPED));
        record.stopped = true;
    }
    record.finished = Some(designcraft_doc::vars::now());
}

/// Whether run `run` still waits for results: its book is open and no other run began.
pub fn running(s: &Session, run: u64) -> bool {
    s.book.as_ref().and_then(|b| b.preflight.as_ref()).is_some_and(|r| r.run == run && r.finished.is_none())
}

/// The book's latest run, going on or ended.
pub fn latest(s: &Session) -> Option<u64> {
    Some(s.book.as_ref()?.preflight.as_ref()?.run)
}

/// Checks everything `run` has left and keeps the results.
fn complete(s: &mut Session, run: &mut BookRun) -> Vec<(String, Checked)> {
    let mut out = Vec::with_capacity(run.len());
    while let Some((_, name)) = run.upcoming() {
        let name = name.to_owned();
        let Some(checked) = run.check_next() else { break };
        store(s, run.id, checked.clone());
        out.push((name, checked));
    }
    finish(s, run.id);
    out
}

/// `book.preflight`.
pub(super) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let mut run = begin(s, p)?;
    complete(s, &mut run);
    let written = run.write_report().transpose();
    let written =
        written.map_err(|e| EngineError::Other(format!("the documents were checked (book.preflightResult), but there is no report: {e}")))?;
    let mut out = result(s)?;
    if let Some(written) = written {
        out["report"] = written;
    }
    Ok(out)
}

/// The latest preflight's result for one member, as it stands now.
struct Standing<'a> {
    checked: &'a Checked,
    counts: Option<(usize, usize)>,
    /// Why there are no counts.
    error: Option<String>,
    stale: bool,
    /// The profile the document has now, or opens with, when it is not the one it was checked with.
    opens_with: Option<Resolved>,
}

impl<'a> Standing<'a> {
    /// `now` is the member's content, open as `window` or else in its file.
    fn new(s: &Session, checked: &'a Checked, now: &Content, window: Option<&DocState>) -> Self {
        let holds = checked.content.as_ref().is_none_or(|content| content.is(now));
        let (mut counts, mut error, mut stale) = (None, None, false);
        match (&checked.found, &now.file) {
            (Ok(found), _) if holds => counts = Some(*found),
            (Err(why), _) if holds => error = Some(why.clone()),
            (Ok(_), Some(OnDisk::Refused(why))) => error = Some(why.clone()),
            (Ok(_), _) => {
                stale = true;
                error = Some(CHANGED.to_owned());
            }
            (Err(why), Some(OnDisk::Refused(_))) => error = Some(why.clone()),
            (Err(why), _) => error = Some(format!("{why} (the document has changed since)")),
        }
        // Only counts depend on the profile.
        let opens_with = checked.profile.as_ref().filter(|_| counts.is_some()).and_then(|used| {
            let now = window.map_or_else(|| checked.kept.resolved(s), |st| in_window(s, st));
            (!same_name(&now.name, &used.name) || now.profile != used.profile).then_some(now)
        });
        Standing { checked, counts, error, stale, opens_with }
    }

    fn json(&self) -> Value {
        let status = match self.counts {
            None => "unknown",
            Some((0, _)) => "clean",
            Some(_) => "errors",
        };
        let mut v = json!({
            "status": status, "errors": self.counts.map(|c| c.0), "warnings": self.counts.map(|c| c.1), "stale": self.stale,
            "profile": self.checked.profile.as_ref().map(profile_json), "profileDiffers": self.opens_with.is_some(),
            "usedOpenDocument": self.checked.live
        });
        if let Some(now) = &self.opens_with {
            v["opensWith"] = profile_json(now);
        }
        if let Some(why) = &self.error {
            v["error"] = json!(why);
        }
        v
    }
}

/// What the `preflight` of a `book.list` row follows from, but for what every row has in common
/// ([`Shared`]).
#[derive(Clone, Debug, PartialEq)]
struct RowKey {
    now: Content,
    /// The profile chosen in the document's window.
    window: Option<DocPreflight>,
}

/// What every row follows from: the run, and what chooses among the user's profiles.
#[derive(Clone, Debug, PartialEq)]
struct Shared {
    run: u64,
    presets: u64,
    working: Option<String>,
    prefs: PreflightPrefs,
}

/// The rows [`Standings::row`] made, by file. `book.list` runs on every frame of the Book panel: a
/// row is made again only when something it follows from changed.
#[derive(Default)]
pub struct Rows {
    shared: Option<Shared>,
    rows: HashMap<String, (RowKey, Value)>,
}

/// Looks up how the book's latest preflight stands for each member `book.list` found.
pub(super) struct Standings<'a> {
    s: &'a Session,
    record: &'a BookPreflight,
    rows: Rows,
}

impl<'a> Standings<'a> {
    /// `None` when the open book was not checked. `rows` are those of the last time.
    pub(super) fn new(s: &'a Session, mut rows: Rows) -> Option<Self> {
        let record = s.book.as_ref()?.preflight.as_deref()?;
        let shared = Shared {
            run: record.run,
            presets: s.presets_revision,
            working: s.preset_defaults.get(PreflightProfile::ID).cloned(),
            prefs: s.prefs.preflight,
        };
        if rows.shared.as_ref() != Some(&shared) {
            rows = Rows { shared: Some(shared), rows: HashMap::new() };
        }
        Some(Standings { s, record, rows })
    }

    /// The `preflight` of the document at `file`, open as `window`: null when it was not checked.
    pub(super) fn row(&mut self, file: &str, disk: OnDisk, window: Option<&DocState>) -> Value {
        // A result stays as it is once it is there, so the key need not hold it.
        let Some(checked) = self.record.of(file) else { return Value::Null };
        let key = RowKey { now: window.map_or_else(|| Content::closed(disk), Content::open), window: window.map(|st| st.preflight.clone()) };
        if let Some((_, row)) = self.rows.rows.get(file).filter(|(made_from, _)| *made_from == key) {
            return row.clone();
        }
        let row = Standing::new(self.s, checked, &key.now, window).json();
        self.rows.rows.insert(file.to_owned(), (key, row.clone()));
        row
    }

    pub(super) fn into_rows(self) -> Rows {
        self.rows
    }
}

/// `book.preflightResult`: the latest preflight as it stands now, null before the first.
pub(super) fn result(s: &Session) -> Result<Value> {
    let b = s.book.as_ref().ok_or_else(no_book)?;
    let Some(record) = b.preflight.as_deref() else { return Ok(Value::Null) };
    let open = open_documents(s);
    let (mut unknown, mut counted) = (0usize, Vec::new());
    let mut members = Vec::new();
    let mut seen = HashSet::new();
    for (index, stored) in b.documents.iter().enumerate() {
        // A refused path is not looked at.
        let (file, disk) = match chapter(b, stored) {
            Ok(file) => {
                let disk = OnDisk::of(&file);
                (file, disk)
            }
            Err(why) => (stored.clone(), OnDisk::Refused(why.to_string())),
        };
        let Some(checked) = record.of(&file) else { continue };
        let id = if open.is_empty() || matches!(disk, OnDisk::Refused(_)) { None } else { location(&file) };
        let window = id.and_then(|id| open.get(&id)).copied();
        let now = window.map_or_else(|| Content::closed(disk), Content::open);
        let standing = Standing::new(s, checked, &now, window);
        let mut row = standing.json();
        row["index"] = json!(index);
        row["path"] = json!(stored);
        row["file"] = json!(file);
        members.push(row);
        // A file listed twice counts once.
        if seen.insert((checked.at, standing.counts.is_some())) {
            match standing.counts {
                Some(found) => counted.push(found),
                None => unknown += 1,
            }
        }
    }
    let mut v = json!({
        "checked": counted.len(), "unknown": unknown, "documentsWithErrors": counted.iter().filter(|c| c.0 > 0).count(),
        "errors": counted.iter().map(|c| c.0).sum::<usize>(), "warnings": counted.iter().map(|c| c.1).sum::<usize>(), "members": members,
        "useEmbedded": record.profile.is_none(), "layers": record.scope.layers, "includeNonPrinting": record.scope.non_printing,
        "pasteboard": record.scope.pasteboard, "running": record.finished.is_none(), "stopped": record.stopped
    });
    if let Some(profile) = &record.profile {
        v["profile"] = profile_json(profile);
    }
    if let Some(at) = record.finished.and_then(utc) {
        v["finished"] = json!(at);
    }
    Ok(v)
}

/// `names`, cut short after [`NAMED`].
fn listed(names: &[&str]) -> String {
    let more = names.len().saturating_sub(NAMED);
    let shown = names.iter().take(NAMED).copied().collect::<Vec<_>>().join(", ");
    if more > 0 { format!("{shown} and {more} more") } else { shown }
}

/// Does what `p`, the parameters of output command `cmd`, asks for with `preflight`, as
/// `cmd::preflight::gate` does for one document: checks the book's `documents` (indices) before
/// anything is written, with the scope of the Preflight Options. `live` says what the output takes,
/// so that the same is checked: false, every document's file, with the profile it opens with; true,
/// a document open in the session as it is there, unsaved changes included, with the profile it has
/// in its window, and the others' files. A document that can't be checked refuses like an error. The
/// result becomes the book's latest preflight, unless one is going on, which goes on undisturbed.
/// Returns the warning for the command's result.
pub(crate) fn book_preflight_gate(s: &mut Session, cmd: &str, p: &Value, documents: &[usize], live: bool) -> Result<Option<String>> {
    let gate = Gate::read(cmd, p)?;
    if gate == Gate::Off || documents.is_empty() {
        return Ok(None);
    }
    let (scope, profiles) = (s.prefs.preflight.scope(), Profiles::of(s));
    let mut run = start(s, cmd, documents, None, scope, profiles, live)?;
    if going_on(s).is_none() {
        register(s, &mut run);
    }
    let results = complete(s, &mut run);
    let (mut errors, mut warnings) = (0, 0);
    let (mut faulty, mut names, mut unknown) = (Vec::new(), Vec::new(), Vec::new());
    for (name, checked) in &results {
        match &checked.found {
            Ok((e, w)) => {
                errors += e;
                warnings += w;
                if *e > 0 {
                    faulty.push(name.as_str());
                }
                if let Some(used) = checked.profile.as_ref().map(|r| r.name.as_str())
                    && !names.contains(&used)
                {
                    names.push(used);
                }
            }
            Err(_) => unknown.push(name.as_str()),
        }
    }
    let mut profile = listed(&names);
    if !faulty.is_empty() {
        profile = format!("{profile}; errors in {}", listed(&faulty));
    }
    let found = gate.settle(errors, warnings, &profile)?;
    if unknown.is_empty() {
        return Ok(found);
    }
    let first = results.iter().find_map(|(_, c)| c.found.as_ref().err()).map_or("", String::as_str);
    let unknown = format!("Preflight could not check {} ({first})", listed(&unknown));
    match gate {
        Gate::Block => Err(EngineError::Other(format!("{unknown}; replace or remove it, or pass preflight \"warn\""))),
        _ => Ok(Some(found.map_or(unknown.clone(), |found| format!("{found}. {unknown}")))),
    }
}

/// The documents (indices) that the pages of a `book.exportPdf` with parameters `p` come from.
fn exported(s: &mut Session, p: &Value) -> Result<Vec<usize>> {
    let all: Vec<usize> = (0..s.book.as_ref().ok_or_else(no_book)?.documents.len()).collect();
    let counts = all.iter().map(|i| member_status(s, *i).map(|status| status.info().map(|m| m.pages))).collect::<Result<Option<Vec<_>>>>()?;
    // Without every page count the range can't be placed: all of them, so that a check names the document at fault.
    Ok(match counts {
        Some(counts) => super::export_parts(&counts, p)?.into_iter().map(|(i, _)| i).collect(),
        None => all,
    })
}

/// [`book_preflight_gate`] of `book.exportPdf`.
pub(super) fn export_gate(s: &mut Session, p: &Value) -> Result<Option<String>> {
    const CMD: &str = "book.exportPdf";
    if Gate::read(CMD, p)? == Gate::Off {
        return Ok(None);
    }
    let documents = exported(s, p)?;
    // The export reads the files.
    book_preflight_gate(s, CMD, p, &documents, false)
}

/// The errors the book's latest preflight found in what a `book.exportPdf` with parameters `p` exports, and the names
/// of the profiles that found them. The export reads the files, so a result counts while it is about what the file
/// holds now, whatever an open window shows. Checks nothing: a document without such a result adds no errors.
pub fn known_export_errors(s: &mut Session, p: &Value) -> Result<(usize, String)> {
    if latest(s).is_none() {
        return Ok((0, String::new()));
    }
    let documents = exported(s, p)?;
    let b = s.book.as_ref().ok_or_else(no_book)?;
    let (mut errors, mut names, mut seen) = (0, Vec::new(), HashSet::new());
    for stored in documents.iter().filter_map(|i| b.documents.get(*i)) {
        let Ok(file) = chapter(b, stored) else { continue };
        let Some(checked) = b.preflight.as_deref().and_then(|record| record.of(&file)) else { continue };
        let Ok((found @ 1.., _)) = checked.found else { continue };
        let holds = checked.content.as_ref().is_some_and(|content| content.is(&Content::closed(OnDisk::of(&file))));
        // A file listed twice counts once.
        if !holds || !seen.insert(checked.at) {
            continue;
        }
        errors += found;
        if let Some(used) = checked.profile.as_ref().map(|r| r.name.as_str())
            && !names.contains(&used)
        {
            names.push(used);
        }
    }
    Ok((errors, listed(&names)))
}
