//! Live preflight for the status bar and the Preflight panel.
//!
//! A check reads every story's composition and every placed graphic's linked file, so on a long
//! document it takes much longer than a frame. On native builds it runs on a worker thread, which
//! checks the newest state of the document it was given; the issues last found for the document
//! stay shown until the check of its current state ends. The worker checks an unchanged document
//! again from time to time, for linked files changed outside the app. The web build and tests
//! check on the interface thread, once per state of the document.

use std::sync::{Arc, Weak};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

use designcraft_compose::Cache;
use designcraft_doc::Document;
use designcraft_engine::cmd::LinkListChecks;
use designcraft_engine::cmd::preflight::{Issue, Scope, check_document_with, resolved};
use designcraft_engine::preflight_profile::{PreflightProfile, RULES};

use crate::DesignApp;

/// Documents whose issues are kept: going back to one shows its issues at once.
const MAX_DOCUMENTS: usize = 8;

// An unchanged document is checked again after as long as its last check took, at least this
// long and at most `REFRESH_MAX`, so the worker is idle at least half the time.
#[cfg(not(target_arch = "wasm32"))]
const REFRESH_MIN: Duration = Duration::from_secs(2);
#[cfg(not(target_arch = "wasm32"))]
const REFRESH_MAX: Duration = Duration::from_secs(5 * 60);
// A check of another document still running this long after it was queued is blocked (a linked
// file on a share that doesn't answer): the active document gets a fresh worker.
#[cfg(not(target_arch = "wasm32"))]
const SUPERSEDE_AFTER: Duration = Duration::from_millis(200);
// Workers alive at once, counting replaced ones still blocked.
#[cfg(not(target_arch = "wasm32"))]
const MAX_WORKERS: usize = 4;
// A worker that couldn't be started, or that ended (a panic in a check), is tried again after
// this long.
#[cfg(not(target_arch = "wasm32"))]
const RETRY_AFTER: Duration = Duration::from_secs(30);
// A worker given no job for this long drops its own compositions, which keep the document they
// were made from alive after it closes.
#[cfg(not(target_arch = "wasm32"))]
const FORGET_AFTER: Duration = Duration::from_secs(60);

/// What a check looks for: the document's profile and the objects in scope.
#[derive(Default, PartialEq)]
struct Rules {
    profile: PreflightProfile,
    scope: Scope,
}

/// A state of a document as a check sees it: which document, which state of it with which
/// compositions (a font reload replaces the cache and bumps the revision), where it is saved
/// (relative links resolve against that), and what is looked for in it. The state isn't kept alive: once it is dropped, no
/// later state can pass for it.
#[derive(Clone, Default)]
struct Checked {
    uid: u64,
    revision: u64,
    doc: Weak<Document>,
    cache: Weak<Cache>,
    path: Option<String>,
    rules: Arc<Rules>,
}

impl Checked {
    fn new(app: &DesignApp) -> Option<(Self, Arc<Document>)> {
        let st = app.session.active()?;
        let of = Checked {
            uid: st.uid,
            revision: st.revision,
            doc: Arc::downgrade(&st.doc),
            cache: Arc::downgrade(&app.session.cache),
            path: st.path.clone(),
            rules: Arc::new(Rules { profile: resolved(&app.session).profile, scope: app.session.prefs.preflight.scope() }),
        };
        Some((of, Arc::clone(&st.doc)))
    }

    fn same(&self, other: &Checked) -> bool {
        self.uid == other.uid
            && self.revision == other.revision
            && self.path == other.path
            && self.rules == other.rules
            && Weak::ptr_eq(&self.cache, &other.cache)
            && self.doc.upgrade().zip(other.doc.upgrade()).is_some_and(|(a, b)| Arc::ptr_eq(&a, &b))
    }
}

/// The place of a check among all checks, in the order they were asked for.
pub(crate) fn next_check() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The issues found for one state of a document.
struct Found {
    of: Checked,
    /// The check's [`next_check`].
    nth: u64,
    issues: Arc<Vec<Issue>>,
    /// How long the check took.
    #[cfg(not(target_arch = "wasm32"))]
    took: Duration,
    /// When the interface last asked for this state (`egui` input time, seconds).
    #[cfg(not(target_arch = "wasm32"))]
    asked_at: f64,
}

#[derive(Default)]
pub(crate) struct State {
    /// The issues last found for each of the documents checked last, oldest first.
    found: Vec<Found>,
    #[cfg(not(target_arch = "wasm32"))]
    worker: Worker,
    /// Checks run on the interface thread.
    #[cfg(test)]
    pub(crate) inline_checks: usize,
}

impl State {
    /// Keeps `found` in place of the issues found before for its document.
    fn keep(&mut self, found: Found) {
        self.found.retain(|f| f.of.uid != found.of.uid);
        if self.found.len() >= MAX_DOCUMENTS {
            self.found.remove(0);
        }
        self.found.push(found);
    }

    /// Stops live preflight work and drops cached issues and queued jobs.
    pub(crate) fn stop(&mut self) {
        self.found.clear();
        #[cfg(not(target_arch = "wasm32"))]
        self.worker.stop();
    }
}

/// Whether the active document is checked while it is edited. Without a document: whether one
/// opened now would be.
pub(crate) fn live(app: &DesignApp) -> bool {
    app.session.active().map_or(app.session.prefs.preflight.enable_for_all, |st| st.preflight.on)
}

/// The issues of the active document: those last found, which may be of an earlier state of it
/// while the worker checks the current one. `None` while the document is not checked, and until the
/// first check of it under its profile ends.
pub(crate) fn issues(app: &mut DesignApp, ctx: &egui::Context) -> Option<Arc<Vec<Issue>>> {
    let now = ctx.input(|i| i.time);
    issues_at(app, ctx, now)
}

fn issues_at(app: &mut DesignApp, ctx: &egui::Context, now: f64) -> Option<Arc<Vec<Issue>>> {
    if !live(app) {
        app.preflight.stop();
        return None;
    }
    let Some((of, doc)) = Checked::new(app) else {
        // A job waiting for the worker would keep a closed document alive.
        #[cfg(not(target_arch = "wasm32"))]
        {
            app.preflight.worker.waiting = None;
            for done in app.preflight.worker.poll() {
                app.preflight.keep(done);
            }
        }
        return None;
    };
    let cache = Arc::clone(&app.session.cache);
    let state = &mut app.preflight;
    #[cfg(not(target_arch = "wasm32"))]
    for mut done in state.worker.poll() {
        done.asked_at = now;
        state.keep(done);
    }
    if let Some(i) = state.found.iter().position(|f| f.of.same(&of)) {
        // The active document's issues are the last to be dropped.
        let shown = state.found.remove(i);
        state.found.push(shown);
    }
    if let Some(found) = state.found.last_mut().filter(|f| f.of.same(&of)) {
        let issues = Arc::clone(&found.issues);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(wait) = state.worker.retry_wait() {
            if wait.is_zero() {
                found.asked_at = now;
                if !state.worker.ask(ctx, of, doc, &cache, true) {
                    // Come back when a new worker may be tried again.
                    ctx.request_repaint_after(RETRY_AFTER);
                }
            } else {
                // Come back when a new worker may be tried.
                ctx.request_repaint_after(wait);
            }
        } else if state.worker.enabled() {
            let wait = refresh_after(found.took).as_secs_f64() - (now - found.asked_at);
            if wait > 0.0 {
                // Come back when the issues are due to be checked again, in case nothing else
                // wakes the interface.
                ctx.request_repaint_after(Duration::from_secs_f64(wait));
            } else {
                found.asked_at = now;
                state.worker.ask(ctx, of, doc, &cache, true);
            }
        }
        return Some(issues);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if state.worker.ask(ctx, of.clone(), Arc::clone(&doc), &cache, false) {
        // Issues found under another profile or scope are not this one's.
        return state.found.iter().find(|f| f.of.uid == of.uid && f.of.rules == of.rules).map(|f| Arc::clone(&f.issues));
    }
    let _ = ctx;
    Some(state.check_here(of, &doc, &cache, now))
}

/// The issues of the active document as it is now, not those of an earlier state of it. `None`
/// while the worker has yet to find them: it is not waited for. Where checks run on this thread (on
/// the web, or when no worker could be started) a check is made here.
pub(crate) fn current(app: &mut DesignApp) -> Option<Arc<Vec<Issue>>> {
    let (of, doc) = Checked::new(app)?;
    let cache = Arc::clone(&app.session.cache);
    if let Some(found) = app.preflight.found.iter().find(|f| f.of.same(&of)) {
        return Some(Arc::clone(&found.issues));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if app.preflight.worker.enabled() {
        return None;
    }
    Some(app.preflight.check_here(of, &doc, &cache, 0.0))
}

/// Whether a check asked for after check `nth` found other issues in the active document, as it is now, than `issues`.
/// Those of the rules that only an explicit check looks at don't count: the checks kept here leave them out.
pub(crate) fn found_others_since(app: &DesignApp, nth: u64, issues: &[Issue]) -> bool {
    let Some(uid) = app.session.active().map(|st| st.uid) else { return false };
    let Some(found) = app.preflight.found.iter().find(|f| f.of.uid == uid && f.nth > nth) else { return false };
    if !Checked::new(app).is_some_and(|(of, _)| found.of.same(&of)) {
        return false;
    }
    let live = |i: &&Issue| RULES.iter().any(|d| d.live && d.id == i.rule && d.category.id() == i.category);
    let (mut before, mut now): (Vec<&Issue>, Vec<&Issue>) = (issues.iter().filter(live).collect(), found.issues.iter().collect());
    before.sort_unstable();
    now.sort_unstable();
    before != now
}

impl State {
    /// Checks `doc`, which is state `of`, on this thread and keeps what it finds.
    fn check_here(&mut self, of: Checked, doc: &Document, cache: &Cache, now: f64) -> Arc<Vec<Issue>> {
        let _ = now;
        let issues = Arc::new(check_document_with(
            doc,
            cache,
            of.path.as_deref().map(std::path::Path::new),
            &of.rules.profile,
            of.rules.scope,
            &mut LinkListChecks::default(),
        ));
        #[cfg(test)]
        {
            self.inline_checks += 1;
        }
        self.keep(Found {
            of,
            nth: next_check(),
            issues: Arc::clone(&issues),
            #[cfg(not(target_arch = "wasm32"))]
            took: Duration::ZERO,
            #[cfg(not(target_arch = "wasm32"))]
            asked_at: now,
        });
        issues
    }
}

/// How long a check that took `took` stays current.
#[cfg(not(target_arch = "wasm32"))]
fn refresh_after(took: Duration) -> Duration {
    took.clamp(REFRESH_MIN, REFRESH_MAX)
}

#[cfg(not(target_arch = "wasm32"))]
struct Job {
    of: Checked,
    /// The check's [`next_check`].
    nth: u64,
    doc: Arc<Document>,
    cache: Arc<Cache>,
}

#[cfg(not(target_arch = "wasm32"))]
struct Channel {
    tx: std::sync::mpsc::SyncSender<Job>,
    rx: std::sync::mpsc::Receiver<Found>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Channel {
    fn drop(&mut self) {
        self.cancel.store(true, std::sync::atomic::Ordering::Release);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Worker {
    channels: Option<Channel>,
    /// The state last asked for.
    asked: Checked,
    /// The job for that state while the worker's queue is full. A newer state replaces it, so at
    /// most one job waits here, one in the queue and one is being checked.
    waiting: Option<Job>,
    /// The jobs queued whose results haven't arrived, oldest (the one being checked) first, each
    /// with when it was queued. The worker answers each job in order, so there are at most two.
    in_flight: std::collections::VecDeque<(Checked, Instant)>,
    /// Worker threads alive, counting replaced ones still blocked.
    live: Arc<std::sync::atomic::AtomicUsize>,
    /// When the worker could not be started, or ended (a panic in a check). Checks run on the
    /// interface thread until a new worker is tried, [`RETRY_AFTER`] later.
    failed: Option<Instant>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Worker {
    /// Whether a worker runs or may be started.
    fn enabled(&self) -> bool {
        self.channels.is_some() || (background() && self.retry_due())
    }

    fn retry_due(&self) -> bool {
        self.failed.is_none_or(|at| at.elapsed() >= RETRY_AFTER)
    }

    /// How long until a new worker may be tried after one failed; `None` while one runs or when
    /// none failed.
    fn retry_wait(&self) -> Option<Duration> {
        if self.channels.is_some() {
            return None;
        }
        self.failed.map(|at| RETRY_AFTER.saturating_sub(at.elapsed()))
    }

    fn stop(&mut self) {
        self.channels = None;
        self.asked = Checked::default();
        self.waiting = None;
        self.in_flight.clear();
    }

    fn fail(&mut self) {
        self.stop();
        self.failed = Some(Instant::now());
    }

    /// Asks the worker for state `of` unless it was the last state asked for (`again` asks for it
    /// anyway). False when background checks are disabled or waiting to retry after a failure, so
    /// the caller checks on its own thread. True when a job is queued/in-flight, or when
    /// [`MAX_WORKERS`] threads are already busy and the interface will be woken once a slot frees.
    fn ask(&mut self, ctx: &egui::Context, of: Checked, doc: Arc<Document>, cache: &Arc<Cache>, again: bool) -> bool {
        self.ask_with(ctx, of, doc, cache, again, background())
    }

    fn ask_with(&mut self, ctx: &egui::Context, of: Checked, doc: Arc<Document>, cache: &Arc<Cache>, again: bool, allow_background: bool) -> bool {
        if self.channels.is_none() {
            if !allow_background || !self.retry_due() {
                return false;
            }
            if self.live.load(std::sync::atomic::Ordering::Acquire) >= MAX_WORKERS {
                return true;
            }
            self.failed = None;
            self.channels = spawn(ctx.clone(), &self.live);
            if self.channels.is_none() {
                self.fail();
                return false;
            }
        }
        self.supersede_blocked(ctx, &of);
        // A state already queued or being checked isn't asked for again.
        let pending = self.in_flight.iter().any(|(job, _)| job.same(&of)) || self.waiting.as_ref().is_some_and(|job| job.of.same(&of));
        if (again && !pending) || !self.asked.same(&of) {
            self.asked = of.clone();
            self.waiting = Some(Job { of, nth: next_check(), doc, cache: Arc::clone(cache) });
        }
        self.send_waiting();
        self.channels.is_some()
    }

    /// Replaces the worker when it is still on a job for another document queued more than
    /// [`SUPERSEDE_AFTER`] ago, unless [`MAX_WORKERS`] are alive. The replaced thread ends when
    /// its check returns; a job queued behind it is asked of the new worker.
    fn supersede_blocked(&mut self, ctx: &egui::Context, of: &Checked) {
        let Some(running) = self.in_flight.front().filter(|(job, _)| job.uid != of.uid).map(|(_, at)| at.elapsed()) else { return };
        if running < SUPERSEDE_AFTER {
            // Come back when it has run that long, in case nothing else wakes the interface.
            ctx.request_repaint_after(SUPERSEDE_AFTER - running);
            return;
        }
        if self.live.load(std::sync::atomic::Ordering::Acquire) >= MAX_WORKERS {
            return;
        }
        if let Some(channels) = spawn(ctx.clone(), &self.live) {
            self.channels = Some(channels);
            self.in_flight.clear();
            self.asked = Checked::default();
        }
    }

    /// Queues the waiting job if the worker's queue has room.
    fn send_waiting(&mut self) {
        let (Some(job), Some(channel)) = (self.waiting.take(), self.channels.as_ref()) else { return };
        let of = job.of.clone();
        match channel.tx.try_send(job) {
            Ok(()) => self.in_flight.push_back((of, Instant::now())),
            Err(std::sync::mpsc::TrySendError::Full(job)) => self.waiting = Some(job),
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => self.fail(),
        }
    }

    /// The results the worker sent since the last poll, oldest first.
    fn poll(&mut self) -> Vec<Found> {
        let Some(channel) = self.channels.as_ref() else { return Vec::new() };
        let mut latest = Vec::new();
        loop {
            match channel.rx.try_recv() {
                Ok(found) => {
                    self.in_flight.pop_front();
                    latest.push(found);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.fail();
                    break;
                }
            }
        }
        // The worker took a job and has room for the next.
        self.send_waiting();
        latest
    }

    /// Waits for the worker's next result.
    #[cfg(test)]
    fn wait(&mut self) -> Option<Found> {
        let found = self.channels.as_ref()?.rx.recv().ok()?;
        self.in_flight.pop_front();
        self.send_waiting();
        Some(found)
    }
}

/// Whether checks run on the worker: not in tests (they can start one with [`start_worker`]) and
/// not with `DESIGNCRAFT_SYNC_RENDER` set.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn background() -> bool {
    !cfg!(test) && std::env::var_os("DESIGNCRAFT_SYNC_RENDER").is_none()
}

/// Counts a worker thread as alive until it ends, however it ends, and wakes the interface
/// when a slot frees at the [`MAX_WORKERS`] cap.
#[cfg(not(target_arch = "wasm32"))]
struct Alive {
    live: Arc<std::sync::atomic::AtomicUsize>,
    ctx: egui::Context,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Alive {
    fn drop(&mut self) {
        if self.live.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) >= MAX_WORKERS {
            self.ctx.request_repaint();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn(ctx: egui::Context, live: &Arc<std::sync::atomic::AtomicUsize>) -> Option<Channel> {
    let (tx, jobs) = std::sync::mpsc::sync_channel::<Job>(1);
    let (done_tx, rx) = std::sync::mpsc::channel::<Found>();
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancelled = Arc::clone(&cancel);
    live.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    let alive = Alive { live: Arc::clone(live), ctx };
    std::thread::Builder::new().name("designcraft-preflight".into()).spawn(move || run_worker(jobs, done_tx, cancelled, alive)).ok()?;
    Some(Channel { tx, rx, cancel })
}

#[cfg(not(target_arch = "wasm32"))]
fn run_worker(
    jobs: std::sync::mpsc::Receiver<Job>,
    done_tx: std::sync::mpsc::Sender<Found>,
    cancelled: Arc<std::sync::atomic::AtomicBool>,
    alive: Alive,
) {
    let mut own = None;
    // The linked files read and what they held, so a file is read once per new time.
    let mut links = LinkListChecks::default();
    loop {
        let job = match jobs.recv_timeout(FORGET_AFTER) {
            Ok(job) => job,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                own = None;
                links = LinkListChecks::default();
                continue;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
            break;
        }
        if done_tx.send(check(&mut own, &mut links, job)).is_err() {
            break;
        }
        alive.ctx.request_repaint();
    }
}

/// Checks `job` with the worker's own compositions, `own`.
#[cfg(not(target_arch = "wasm32"))]
fn check(own: &mut Option<(u64, Cache)>, links: &mut LinkListChecks, job: Job) -> Found {
    let started = Instant::now();
    let issues = check_document_with(
        &job.doc,
        reader(own, &job),
        job.of.path.as_deref().map(std::path::Path::new),
        &job.of.rules.profile,
        job.of.rules.scope,
        links,
    );
    // The checked state isn't kept alive by its check once the result is sent.
    drop(job.doc);
    Found { of: job.of, nth: job.nth, issues: Arc::new(issues), took: started.elapsed(), asked_at: 0.0 }
}

/// The cache a worker checks `job` with: a cache over the interface thread's cache, which the
/// worker reads and never writes. The worker keeps it for the next job of the same document over
/// the same cache.
#[cfg(not(target_arch = "wasm32"))]
fn reader<'a>(own: &'a mut Option<(u64, Cache)>, job: &Job) -> &'a Cache {
    let reuse = own.as_ref().is_some_and(|(uid, c)| *uid == job.of.uid && c.base().is_some_and(|b| Arc::ptr_eq(b, &job.cache)));
    if !reuse {
        *own = None;
    }
    &own.get_or_insert_with(|| (job.of.uid, Cache::over(Arc::clone(&job.cache)))).1
}

/// Starts the worker in a test, where checks otherwise run on the interface thread.
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
pub(crate) fn start_worker(app: &mut DesignApp, ctx: &egui::Context) {
    app.preflight.worker.channels = spawn(ctx.clone(), &app.preflight.worker.live);
}

#[cfg(test)]
mod tests;
