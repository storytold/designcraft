//! The Preflight panel's body: the status line, the issues as a tree of categories, kinds and
//! rows, Info on the selected issue, and the page range the list is limited to.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Weak};

use craft_behavior::{DisplayOrder, EditEvent, IconId, ItemSource, Selection, SelectionChange};
use craft_theme::variant::Tone;
use craft_ui_widgets::contract::{
    ActivateOn, Bind, CollectionEvent, CollectionResponse, LeadSource, Politeness, Props as _, SelectMode, Show as _, ShowCollection as _, Sizing,
    Validity, announce, scroll_step,
};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::list::{List, ListRow, RowEvent, RowInk, TrailingFace, TrailingPart};
use craft_ui_widgets::primitives::IconSpec;
use craft_ui_widgets::runtime::env::Message;
use craft_ui_widgets::style::TypeRole;
use craft_ui_widgets::text::{SelectableText, TextField};
use designcraft_compose::Cache;
use designcraft_doc::Document;
use designcraft_engine::cmd::preflight::info::{grouped, info_of, label_of};
use designcraft_engine::cmd::preflight::{Issue, Places, Scope, check_active, counts, in_open_book, pages, resolved};
use designcraft_engine::preflight_profile::PreflightProfile;
use egui::Ui;
use serde_json::json;

use crate::DesignApp;
use crate::i18n::{count_label, tr};
use crate::panels::properties::{block, sub};
use crate::theme::Tokens;
use crate::widgets::{FIELD_H, divider};

/// The rows of the tree shown before it scrolls.
const ROWS_SHOWN: u16 = 16;
/// The Page column's button, which goes to the issue.
const PAGE_PART: TrailingPart = TrailingPart::new(0);

/// A document as the panel tells them apart: `(uid, identity_epoch)`.
type DocKey = (u64, u64);

/// A row of the tree. An issue is known by what it says, never by its place in the list, so a
/// recheck keeps its row, its selection and a press on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RowKey {
    Category(&'static str),
    Kind(&'static str),
    Issue(u64),
    /// Says how many issues of the kind the row limit leaves out.
    More(&'static str),
}

/// The keys of `issues`: their kind, message, item and page, and which one it is of several alike.
fn keys(issues: &[Issue]) -> Vec<u64> {
    let mut alike: HashMap<u64, u32> = HashMap::new();
    let key = |i: &Issue| {
        let mut hasher = DefaultHasher::new();
        (i.kind, &i.message, i.item, i.page).hash(&mut hasher);
        let same = hasher.finish();
        let nth = alike.entry(same).and_modify(|n| *n += 1).or_insert(0);
        nth.hash(&mut hasher);
        hasher.finish()
    };
    issues.iter().map(key).collect()
}

#[derive(Debug)]
struct Line {
    key: RowKey,
    depth: usize,
    text: String,
    /// `Some(open)` for a category or a kind.
    open: Option<bool>,
    /// Its place in the issues, for an issue.
    issue: Option<usize>,
    /// Its page or parent page, for an issue that has one.
    place: Option<String>,
    /// What the line under its issues says, for a kind the row limit cuts.
    more: Option<String>,
}

/// What the tree was made from: it is made again when one of these changes.
#[derive(Clone, Debug)]
struct Source {
    doc: DocKey,
    revision: u64,
    issues: Arc<Vec<Issue>>,
    pages: Option<Vec<usize>>,
    closed: HashSet<RowKey>,
    limit: Option<u32>,
    language: String,
    absolute_pages: bool,
}

impl Source {
    fn same(&self, other: &Source) -> bool {
        Arc::ptr_eq(&self.issues, &other.issues)
            && (self.doc, self.revision, &self.pages, self.limit, self.absolute_pages)
                == (other.doc, other.revision, &other.pages, other.limit, other.absolute_pages)
            && self.closed == other.closed
            && self.language == other.language
    }
}

/// The tree as it is shown.
#[derive(Debug)]
struct Tree {
    of: Source,
    lines: Vec<Line>,
    /// The issues on the pages listed, by key: rows that are closed away or over the limit too.
    listed: HashMap<u64, usize>,
    errors: usize,
    warnings: usize,
    /// How many issues are on other pages.
    elsewhere: usize,
}

impl Tree {
    fn new(app: &DesignApp, of: Source) -> Self {
        let Some(st) = app.session.active() else {
            return Tree { of, lines: Vec::new(), listed: HashMap::new(), errors: 0, warnings: 0, elsewhere: 0 };
        };
        let all = keys(&of.issues);
        let on = match &of.pages {
            Some(wanted) => pages::listed(&st.doc, &app.session.cache, &of.issues, wanted),
            None => vec![true; of.issues.len()],
        };
        // Places in the whole list, of the issues listed.
        let places: Vec<usize> = on.iter().enumerate().filter(|(_, on)| **on).map(|(i, _)| i).collect();
        let issues: Vec<Issue> = places.iter().filter_map(|i| of.issues.get(*i).cloned()).collect();
        let (errors, warnings) = counts(&issues);
        let tr = |s: &str| tr(&of.language, s).to_owned();
        let limit = of.limit.map_or(usize::MAX, |n| n.max(1) as usize);
        let heading = |label: &str, n: usize, more: bool| format!("{} ({n}{})", tr(label), if more { "+" } else { "" });
        let not_shown = |n: usize| tr("{n} more not shown. Raise the limit or filter pages to see them.").replace("{n}", &n.to_string());
        let named = Places::new(&st.doc, &issues);
        let mut lines = Vec::new();
        for category in grouped(&issues) {
            let shown = |rows: &[usize]| rows.len().min(limit);
            let n: usize = category.kinds.iter().map(|k| shown(&k.rows)).sum();
            let more = category.kinds.iter().any(|k| k.rows.len() > limit);
            let key = RowKey::Category(category.label);
            let open = !of.closed.contains(&key);
            lines.push(Line { key, depth: 0, text: heading(category.label, n, more), open: Some(open), issue: None, place: None, more: None });
            for kind in category.kinds.iter().filter(|_| open) {
                let left_out = kind.rows.len().saturating_sub(limit);
                let more = (left_out > 0).then(|| not_shown(left_out));
                let key = RowKey::Kind(kind.kind);
                let open = !of.closed.contains(&key);
                let text = heading(label_of(kind.kind), shown(&kind.rows), more.is_some());
                lines.push(Line { key, depth: 1, text, open: Some(open), issue: None, place: None, more: more.clone() });
                if !open {
                    continue;
                }
                for at in kind.rows.iter().take(limit).filter_map(|r| places.get(*r)) {
                    let (Some(issue), Some(key)) = (of.issues.get(*at), all.get(*at)) else { continue };
                    let place = named.name(issue, |page| app.session.page_label(page));
                    let text = issue.message.clone();
                    lines.push(Line { key: RowKey::Issue(*key), depth: 2, text, open: None, issue: Some(*at), place, more: None });
                }
                if let Some(text) = more {
                    lines.push(Line { key: RowKey::More(kind.kind), depth: 2, text, open: None, issue: None, place: None, more: None });
                }
            }
        }
        let listed = places.iter().filter_map(|i| Some((*all.get(*i)?, *i))).collect();
        let elsewhere = of.issues.len() - issues.len();
        Tree { of, lines, listed, errors, warnings, elsewhere }
    }

    fn issue(&self, key: u64) -> Option<&Issue> {
        self.of.issues.get(*self.listed.get(&key)?)
    }
}

impl DisplayOrder<RowKey> for Tree {
    fn len(&self) -> usize {
        self.lines.len()
    }
    fn key(&self, at: usize) -> RowKey {
        self.lines[at].key
    }
    fn index_of(&self, key: &RowKey) -> Option<usize> {
        self.lines.iter().position(|l| l.key == *key)
    }
    fn depth(&self, at: usize) -> usize {
        self.lines.get(at).map_or(0, |l| l.depth)
    }
    fn has_children(&self, at: usize) -> bool {
        self.lines.get(at).is_some_and(|l| l.open.is_some())
    }
    fn open(&self, at: usize) -> bool {
        self.lines.get(at).is_some_and(|l| l.open == Some(true))
    }
    fn enabled(&self, at: usize) -> bool {
        self.lines.get(at).is_some_and(|l| !matches!(l.key, RowKey::More(_)))
    }
    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.lines.get(at).map(|l| std::borrow::Cow::Borrowed(l.text.as_str()))
    }
}

impl ItemSource<RowKey> for Tree {}

/// What the panel remembers of a document while it is open.
#[derive(Clone, Debug, Default)]
struct DocView {
    /// The categories and kinds that are closed.
    closed: HashSet<RowKey>,
    selected: Option<u64>,
}

/// The page range the list is limited to. It belongs to the document it was typed for.
#[derive(Clone, Debug, Default)]
struct PageRange {
    doc: Option<DocKey>,
    /// The field's text.
    text: String,
    /// The last text that names pages, and those pages (`None`: every page).
    valid: String,
    pages: Option<Vec<usize>>,
    /// The message under the field when it was last announced.
    said: Option<String>,
}

/// A check asked for with File › Preflight….
#[derive(Clone, Debug)]
struct CheckedNow {
    doc: DocKey,
    /// The state of the document it saw, with its compositions. A selection makes a new revision of the same state.
    state: Weak<Document>,
    cache: Weak<Cache>,
    /// Its place among the checks ([`crate::preflight_worker::next_check`]).
    nth: u64,
    rules: Rules,
    /// Whether live preflight was on.
    live: bool,
    issues: Arc<Vec<Issue>>,
    /// "14:03 UTC"; empty where there is no clock.
    time: String,
}

type Rules = (PreflightProfile, Scope);

/// The kinds last seen in a document, to say when one is gone.
#[derive(Clone, Debug)]
struct Seen {
    doc: DocKey,
    rules: Rules,
    issues: Arc<Vec<Issue>>,
    kinds: BTreeSet<&'static str>,
}

/// The panel's state, for this session.
#[derive(Clone, Debug, Default)]
pub(crate) struct PanelState {
    docs: HashMap<DocKey, DocView>,
    range: PageRange,
    tree: Option<Arc<Tree>>,
    now: Option<CheckedNow>,
    seen: Option<Seen>,
    /// Whether the document belongs to the open book, asked when the selection or the book changes: it reads the disk.
    in_book: Option<((DocKey, u64, Option<String>), bool)>,
}

fn doc_key(app: &DesignApp) -> Option<DocKey> {
    app.session.active().map(|st| (st.uid, st.identity_epoch))
}

fn rules(app: &DesignApp) -> Rules {
    (resolved(&app.session).profile, app.session.prefs.preflight.scope())
}

/// The panel's page range as `preflight.run` and `preflight.report` take it: `None` for all pages.
/// Once a page it names is gone, the pages left of it, which the panel goes on to list.
pub(crate) fn page_range(app: &DesignApp) -> Option<String> {
    let range = &app.ui.preflight_list.range;
    let doc = &app.session.active()?.doc;
    if range.doc != doc_key(app) || range.valid.trim().is_empty() {
        return None;
    }
    let numbering = crate::dialogs::typed_page_numbering(app);
    if pages::read_range(doc, &range.valid, numbering).is_ok() {
        return Some(range.valid.clone());
    }
    let left: Vec<usize> = range.pages.iter().flatten().copied().filter(|p| *p < doc.page_count()).collect();
    // With none left the command says why it can't check them.
    Some(if left.is_empty() { range.valid.clone() } else { designcraft_doc::page_range::format_page_range(doc, &left, numbering) })
}

/// Sets the field to `text` (`app.preflightPageRange`). Text that names no pages keeps the filter
/// and is the error.
pub(crate) fn set_page_range(app: &mut DesignApp, text: &str) -> Result<(), String> {
    let doc = doc_key(app).ok_or("no document")?;
    let mut state = std::mem::take(&mut app.ui.preflight_list);
    state.range.follow(doc);
    let error = state.range.set(app, text.to_owned());
    app.ui.preflight_list = state;
    error.map_or(Ok(()), Err)
}

impl PageRange {
    /// Another document's range is dropped.
    fn follow(&mut self, doc: DocKey) {
        if self.doc != Some(doc) {
            *self = PageRange { doc: Some(doc), ..PageRange::default() };
        }
    }

    /// Takes `text` as typed. Returns the message when it names no pages.
    fn set(&mut self, app: &DesignApp, text: String) -> Option<String> {
        let read = app.session.active().map(|st| pages::read_range(&st.doc, &text, crate::dialogs::typed_page_numbering(app)));
        self.text = text;
        match read? {
            Ok(pages) => {
                self.valid.clone_from(&self.text);
                self.pages = pages;
                None
            }
            Err(_) => Some(tr(&app.ui.language, "Page range not understood: {text}").replace("{text}", self.text.trim())),
        }
    }
}

/// File › Preflight…: shows the panel and checks the document now, whether or not it is checked
/// while it is edited.
pub(crate) fn check_now(app: &mut DesignApp) -> Result<serde_json::Value, String> {
    app.run("window.panel.activate", json!({"panel": "preflight"}))?;
    let doc = doc_key(app).ok_or("no document")?;
    let nth = crate::preflight_worker::next_check();
    let issues = check_active(&mut app.session).map_err(|e| e.to_string())?;
    let (errors, warnings) = counts(&issues);
    let time = designcraft_engine::cmd::preflight::report::utc(designcraft_doc::vars::now());
    // The clock part of 2026-12-20T14:03:05Z.
    let time = time.as_deref().and_then(|t| t.split_once('T')?.1.get(..5).map(|t| format!("{t} UTC"))).unwrap_or_default();
    let live = crate::preflight_worker::live(app);
    let state = app.session.active().map_or_else(Weak::new, |st| Arc::downgrade(&st.doc));
    let cache = Arc::downgrade(&app.session.cache);
    app.ui.preflight_list.now = Some(CheckedNow { doc, state, cache, nth, rules: rules(app), live, issues: Arc::new(issues), time });
    Ok(json!({"errors": errors, "warnings": warnings}))
}

/// What a pass of the panel asks for.
enum Ask {
    Go(Issue),
    Open(RowKey, bool),
}

/// The panel below its header.
pub(super) fn show(app: &mut DesignApp, ui: &mut Ui) {
    let found = crate::preflight_worker::issues(app, ui.ctx());
    let live = crate::preflight_worker::live(app);
    let Some(doc) = doc_key(app) else {
        status(app, ui, (live, false), None, None);
        divider(ui);
        return;
    };
    let mut state = std::mem::take(&mut app.ui.preflight_list);
    state.docs.retain(|(uid, epoch), _| app.session.documents().iter().any(|st| (st.uid, st.identity_epoch) == (*uid, *epoch)));
    state.range.follow(doc);
    // A page range names other pages once pages come or go.
    let typed = std::mem::take(&mut state.range.text);
    let valid = state.range.valid.clone();
    let mut error = state.range.set(app, valid);
    if typed != state.range.valid {
        error = state.range.set(app, typed.clone());
    }
    state.range.text = typed;

    if state.now.as_ref().is_some_and(|now| !holds(app, now)) {
        state.now = None;
    }
    if state.now.is_none() {
        say_fixed(app, &mut state.seen, doc, found.as_ref());
    }
    let issues = state.now.as_ref().map(|now| Arc::clone(&now.issues)).or(found);
    let tree = issues.map(|issues| tree(app, &mut state, doc, issues));
    let checked = state.now.as_ref().filter(|now| !now.live).map(|now| now.time.clone());
    status(app, ui, (live || checked.is_some(), tree.is_none()), tree.as_deref(), checked.as_deref());
    divider(ui);
    let mut ask = None;
    match &tree {
        Some(tree) => {
            ask = rows(app, ui, &mut state, doc, tree);
            divider(ui);
            info(app, ui, &mut state, doc, tree);
        }
        None if !live => {
            Text::new(tr(&app.ui.language, "Preflight is off for this document.").to_owned()).sizing(Sizing::FillWidth).show(ui);
        }
        None => {}
    }
    divider(ui);
    page_field(app, ui, &mut state.range, doc, error, tree.is_some() || live);
    if let Some(Ask::Open(key, open)) = &ask {
        let closed = &mut state.docs.entry(doc).or_default().closed;
        if *open {
            closed.remove(key)
        } else {
            closed.insert(*key)
        };
        ui.ctx().request_repaint();
    }
    app.ui.preflight_list = state;
    if let Some(Ask::Go(issue)) = ask {
        super::preflight_go_to(app, &issue);
    }
}

/// Whether what File › Preflight… found still stands, for the panel and before output. With live preflight on it does
/// until the document changes or a later check finds something else in it, such as a linked file that is gone; with it
/// off, until it is turned on.
fn holds(app: &DesignApp, now: &CheckedNow) -> bool {
    let live = crate::preflight_worker::live(app);
    let same = Some(now.doc) == doc_key(app) && now.live == live && now.rules == rules(app);
    let seen = now.state.upgrade().zip(app.session.active()).is_some_and(|(seen, st)| Arc::ptr_eq(&seen, &st.doc))
        && Weak::ptr_eq(&now.cache, &Arc::downgrade(&app.session.cache));
    same && (!live || (seen && !crate::preflight_worker::found_others_since(app, now.nth, &now.issues)))
}

/// What File › Preflight… found in the active document, every rule of its profile included, while it stands.
pub(crate) fn checked_now(app: &DesignApp) -> Option<Arc<Vec<Issue>>> {
    app.ui.preflight_list.now.as_ref().filter(|now| holds(app, now)).map(|now| Arc::clone(&now.issues))
}

/// Says which kinds of issue are gone since the last check of the document under the same rules.
fn say_fixed(app: &mut DesignApp, seen: &mut Option<Seen>, doc: DocKey, found: Option<&Arc<Vec<Issue>>>) {
    let Some(issues) = found else { return };
    if seen.as_ref().is_some_and(|s| Arc::ptr_eq(&s.issues, issues)) {
        return;
    }
    let now = Seen { doc, rules: rules(app), issues: Arc::clone(issues), kinds: issues.iter().map(|i| i.kind).collect() };
    if let Some(before) = seen.replace(now)
        && let Some(now) = seen.as_ref()
        && before.doc == doc
        && before.rules == now.rules
    {
        let gone: Vec<&str> = before.kinds.difference(&now.kinds).map(|kind| tr(&app.ui.language, label_of(kind))).collect();
        if !gone.is_empty() {
            let message = tr(&app.ui.language, "{kind} fixed").replace("{kind}", &gone.join(", "));
            app.status_announced(message);
        }
    }
}

/// The tree of `issues`, the last one when nothing it was made from changed.
fn tree(app: &DesignApp, state: &mut PanelState, doc: DocKey, issues: Arc<Vec<Issue>>) -> Arc<Tree> {
    let of = Source {
        doc,
        revision: app.session.active().map_or(0, |st| st.revision),
        issues,
        pages: state.range.pages.clone(),
        closed: state.docs.get(&doc).map(|d| d.closed.clone()).unwrap_or_default(),
        limit: app.session.prefs.preflight.row_limit,
        language: app.ui.language.clone(),
        absolute_pages: app.session.prefs.absolute_page_numbers,
    };
    if let Some(held) = state.tree.as_ref().filter(|t| t.of.same(&of)) {
        return Arc::clone(held);
    }
    let made = Arc::new(Tree::new(app, of));
    state.tree = Some(Arc::clone(&made));
    made
}

/// The status dot and the counts. `checked`: when File › Preflight… checked the document that is
/// not checked while it is edited.
fn status(app: &DesignApp, ui: &mut Ui, (on, checking): (bool, bool), tree: Option<&Tree>, checked: Option<&str>) {
    let lang = app.ui.language.as_str();
    let (errors, warnings) = tree.map_or((0, 0), |t| (t.errors, t.warnings));
    let found = tree.map_or(0, |t| t.of.issues.len());
    let mut text = if !on {
        tr(lang, "Preflight is off").to_owned()
    } else if checking {
        tr(lang, "Checking").to_owned()
    } else if errors + warnings == 0 {
        tr(lang, "No errors").to_owned()
    } else {
        format!("{}, {}", count_label(lang, "errors", errors), count_label(lang, "warnings", warnings))
    };
    if let Some(tree) = tree.filter(|t| t.of.pages.is_some() && found > 0) {
        text = tr(lang, "{counts} on pages {pages} ({n} more elsewhere)")
            .replace("{counts}", &text)
            .replace("{n}", &tree.elsewhere.to_string())
            .replace("{pages}", &shown_range(app, tree));
    }
    let b = block(ui, FIELD_H);
    // The status dot is drawing only; the status text after it is what is read out.
    let t = Tokens::get(ui.ctx());
    dot(ui.painter(), &t, sub(b, 0.0, 6.0, 10.0, 10.0).center(), if on && !checking { Some(errors) } else { None }, on);
    let shown = Text::new(text).show_at(ui, sub(b, 16.0, 0.0, (b.width() - 16.0).max(40.0), FIELD_H));
    ui.ctx().accesskit_node_builder(shown.id, |b| b.set_live(egui::accesskit::Live::Polite));
    if let Some(time) = checked {
        let text = if time.is_empty() { "Checked now; live preflight is off" } else { "Checked {time}; live preflight is off" };
        Text::new(tr(lang, text).replace("{time}", time)).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
    }
}

fn shown_range(app: &DesignApp, tree: &Tree) -> String {
    let Some(st) = app.session.active() else { return String::new() };
    designcraft_doc::page_range::format_page_range(&st.doc, tree.of.pages.as_deref().unwrap_or_default(), crate::dialogs::typed_page_numbering(app))
}

/// The preflight light at `at`: green without errors, red with them, dim while checking (`errors`
/// is `None`), a ring while preflight is off.
pub(crate) fn dot(painter: &egui::Painter, t: &Tokens, at: egui::Pos2, errors: Option<usize>, on: bool) {
    const RADIUS: f32 = 4.0;
    if !on {
        painter.circle_stroke(at, RADIUS, egui::Stroke::new(1.0, t.text_dim));
        return;
    }
    let color = match errors {
        None => t.text_dim,
        Some(0) => t.good,
        Some(_) => t.bad,
    };
    painter.circle_filled(at, RADIUS, color);
}

/// Whether the page and the object `issue` names are still there to go to.
fn target_exists(app: &DesignApp, issue: &Issue) -> bool {
    app.session.active().is_some_and(|st| {
        let doc = &st.doc;
        let object = |id: u64| {
            let id = designcraft_doc::ItemId(id);
            doc.item(id).is_some() || doc.anchored_items().iter().any(|(_, it)| it.id == id)
        };
        issue.item.is_none_or(object) && issue.page.is_none_or(|p| p < doc.page_count())
    })
}

/// A row's name: "Error: Overset text: 12 characters, page 3, item 8".
pub(super) fn row_name(lang: &str, issue: &Issue, place: Option<&str>) -> String {
    let mut name = format!("{}: {}", tr(lang, if issue.is_error() { "Error" } else { "Warning" }), issue.message);
    if let Some(place) = place {
        let place = if issue.page.is_some() { tr(lang, "page {page}").replace("{page}", place) } else { place.to_owned() };
        name.push_str(&format!(", {place}"));
    }
    if let Some(item) = issue.item {
        name.push_str(&format!(", {}", tr(lang, "item {item}").replace("{item}", &item.to_string())));
    }
    name
}

/// The tree. A click, Enter or Space on an issue selects it and goes to it; the arrow keys only select.
fn rows(app: &DesignApp, ui: &mut Ui, state: &mut PanelState, doc: DocKey, tree: &Tree) -> Option<Ask> {
    let lang = app.ui.language.as_str();
    let view = state.docs.entry(doc).or_default();
    // An issue that is gone is no longer selected.
    view.selected = view.selected.filter(|key| tree.listed.contains_key(key));
    if tree.lines.is_empty() {
        return None;
    }
    let selection = view.selected.map_or_else(Selection::default, |key| Selection::single(RowKey::Issue(key)));
    let out = List::<RowKey>::new(tr(lang, "Preflight issues").to_owned())
        .id(egui::Id::unique(("preflight-issues", doc)))
        .select(SelectMode::Single)
        .activate(ActivateOn::Click)
        .tree(true)
        .max_rows(ROWS_SHOWN)
        .sizing(Sizing::FillWidth)
        .selection(Bind::given(selection))
        .show_items(ui, tree, &mut |_, icx| {
            let Some(line) = tree.lines.get(icx.at) else { return ListRow::spacer() };
            let row = ListRow::new(line.text.clone()).depth(line.depth).state(icx.row.clone());
            let Some(issue) = line.issue.and_then(|at| tree.of.issues.get(at)) else {
                let row = if line.open.is_some() { row.group(line.open == Some(true)) } else { row.ink(RowInk::Dimmed) };
                return match &line.more {
                    Some(more) => row.description(more.clone()),
                    None => row,
                };
            };
            let (icon, tone) = if issue.is_error() { ("error", Tone::Bad) } else { ("warning", Tone::Warn) };
            let mut row = row.icon(IconSpec::svg(IconId::new(icon))).tone(tone).accessible_name(row_name(lang, issue, line.place.as_deref()));
            if icx.row.selected && !target_exists(app, issue) {
                row = row.ink(RowInk::Dimmed);
            }
            match &line.place {
                Some(place) if issue.page.is_some() => {
                    let go = tr(lang, "Go to page {page}").replace("{page}", place);
                    row.trailing_part(PAGE_PART, TrailingFace::Strong(place.clone().into()), go)
                }
                place => row.trailing(place.clone().unwrap_or_else(|| "-".into())),
            }
        });
    show_more_line(ui, tree, &out);
    let mut ask = None;
    let go = |key: u64| tree.issue(key).filter(|i| target_exists(app, i)).cloned().map(Ask::Go);
    let moved = out.events.iter().any(|event| matches!(event, CollectionEvent::LeadMoved { .. }));
    for event in out.events {
        match event {
            // Space on the selected issue; on one that isn't selected yet it selects without moving.
            CollectionEvent::Picked { key: RowKey::Issue(key), .. } if out.activation_clicks < 2 => ask = go(key),
            CollectionEvent::Selection { change: SelectionChange::Set(keys), by: LeadSource::Keys, .. } if !moved => {
                if let Some(RowKey::Issue(key)) = keys.last() {
                    view.selected = Some(*key);
                    ask = go(*key);
                }
            }
            // The second click of a double click went there already.
            CollectionEvent::Activate(RowKey::Issue(key)) if out.activation_clicks < 2 => {
                view.selected = Some(key);
                ask = go(key);
            }
            CollectionEvent::Item(RowKey::Issue(key), RowEvent::Trailing { part, .. }) if part == PAGE_PART => {
                view.selected = Some(key);
                ask = go(key);
            }
            CollectionEvent::Activate(key @ (RowKey::Category(_) | RowKey::Kind(_))) if out.activation_clicks < 2 => {
                ask = Some(Ask::Open(key, view.closed.contains(&key)));
            }
            CollectionEvent::Open(change) => ask = Some(Ask::Open(change.key, change.open)),
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                if let Some(RowKey::Issue(key)) = keys.last() {
                    view.selected = Some(*key);
                }
            }
            _ => {}
        }
    }
    ask
}

/// Scrolls the line that says how many issues are left out into view when a key moves the current row to the issue
/// above it: the line is no row the keys can reach.
fn show_more_line(ui: &Ui, tree: &Tree, list: &CollectionResponse<RowKey, RowEvent>) {
    let moved = list.events.iter().rev().find_map(|event| match event {
        CollectionEvent::LeadMoved { key, by } => Some((*key, *by)),
        _ => None,
    });
    let Some((current @ RowKey::Issue(_), LeadSource::Keys)) = moved else { return };
    let under = tree.index_of(&current).and_then(|at| tree.lines.get(at + 1));
    if !under.is_some_and(|line| matches!(line.key, RowKey::More(_))) {
        return;
    }
    let Some(row) = list.shown.iter().find(|row| row.key == current).map(|row| row.rect) else { return };
    let line = row.translate(egui::vec2(0.0, row.height()));
    // `scroll_step` takes only what lies past the view sideways, so the view it gets is the rows' left edge. The list
    // then scrolls by its own height, up or down, and its current row stays (`List::reveal` would move it to the line).
    let edge = egui::Rect::from_min_max(line.left_top(), line.left_bottom());
    scroll_step(ui.ctx(), list.response.id, edge, &[line], true);
}

/// Info: what the selected issue means, why it is reported and how to fix it.
fn info(app: &DesignApp, ui: &mut Ui, state: &mut PanelState, doc: DocKey, tree: &Tree) {
    let lang = app.ui.language.as_str();
    let selected = state.docs.get(&doc).and_then(|d| d.selected);
    let label = tr(lang, "Info").to_owned();
    Text::new(label.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
    let Some((key, issue)) = selected.and_then(|key| Some((key, tree.issue(key)?))) else {
        let text = tr(lang, "Select an error to see details.");
        SelectableText::new(label, text).multiline().sizing(Sizing::FillWidth).id_salt("preflight_info").show(ui);
        return;
    };
    let book = app.session.book.as_ref().map(|b| format!("{} {}", b.path, b.documents.len()));
    let asked = (doc, key, book);
    if state.in_book.as_ref().is_none_or(|(held, _)| *held != asked) {
        let member = asked.2.is_some() && in_open_book(&app.session);
        state.in_book = Some((asked, member));
    }
    let member = state.in_book.as_ref().is_some_and(|(_, member)| *member);
    let mut text = format!("{}\n{}", tr(lang, label_of(issue.kind)), issue.message);
    if !target_exists(app, issue) {
        text.push_str(&format!("\n{}", tr(lang, "This item is no longer in the document.")));
    }
    if let Some(info) = info_of(issue.kind) {
        text.push_str(&format!("\n\n{}\n{}\n\n{}", tr(lang, "Why this is reported"), tr(lang, info.why), tr(lang, "How to fix it")));
        for step in info.steps(member) {
            text.push_str(&format!("\n{}", tr(lang, step)));
        }
    }
    SelectableText::new(label, &text).multiline().sizing(Sizing::FillWidth).id_salt("preflight_info").show(ui);
}

/// The Pages field and, under it, why its text names no pages; the message is announced when it comes or changes.
fn page_field(app: &DesignApp, ui: &mut Ui, range: &mut PageRange, doc: DocKey, error: Option<String>, enabled: bool) {
    use craft_ui::contract::ShowContainer as _;
    let lang = app.ui.language.as_str();
    let mut text = range.text.clone();
    let mut restore = false;
    craft_ui_widgets::form::Field::new(tr(lang, "Pages:").to_owned()).id_salt("preflight_pages_row").show(ui, |ui, _| {
        let refused = |error: &Option<String>, _: &String| match error {
            Some(why) => Validity::Error(Message::new(why.clone())),
            None => Validity::Ok,
        };
        let out = TextField::new(tr(lang, "Pages").to_owned(), Bind::given(range.text.clone()).check_with(error.clone(), refused))
            .placeholder(tr(lang, "All").to_owned())
            .enabled(enabled)
            .edit_target(doc)
            .id_salt("preflight_pages")
            .sizing(Sizing::FillWidth)
            .show(ui);
        for event in &out.events {
            event.apply(&mut text);
            restore |= matches!(event, EditEvent::Cancel { .. });
        }
    });
    if restore {
        text.clone_from(&range.valid);
    }
    if text != range.text {
        let _ = range.set(app, text);
        ui.ctx().request_repaint();
    }
    // A measuring run announces nothing.
    if range.said != error && !super::super::separations::measuring(ui) {
        if let Some(why) = &error {
            announce(ui.ctx(), why.clone(), Politeness::Polite);
        }
        range.said = error;
        // The field shows and drops its message a frame later.
        ui.ctx().request_repaint();
    }
}
