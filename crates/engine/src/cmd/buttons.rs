//! Window › Interactive › Buttons and Forms: objects that act on events (release, roll over, focus,
//! …) in an interactive PDF, each event with an ordered list of actions that can be switched off,
//! reordered and deleted.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use designcraft_doc::{
    ActionEntry, Button, ButtonAction, ButtonEvent, Document, ExportTarget, IssueReason, Item, ItemId, ViewZoom, VisibilityTarget, Zoom,
    button_issues,
};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_selection, targets};
use crate::{DocState, Result, Session};

/// The params an action reads, besides `action`: `button.editAction` merges the ones it is given
/// into the action's current values.
const ACTION_PARAMS: [&str; 12] = ["page", "zoom", "url", "anchor", "document", "anchorName", "targets", "object", "state", "wrap", "path", "view"];

/// From this many issues of one export on, the export gives one warning with the count.
const COLLAPSE_WARNINGS_AT: usize = 10;

/// One action of each kind, in the order Add Action lists them: what `button.actionKinds` reads
/// `supported()` from.
fn kinds() -> [ButtonAction; 15] {
    let zoom = Zoom::Inherit;
    [
        ButtonAction::GoToPage { page: 0, zoom },
        ButtonAction::GoToFirstPage { zoom },
        ButtonAction::GoToLastPage { zoom },
        ButtonAction::GoToNextPage { zoom },
        ButtonAction::GoToPreviousPage { zoom },
        ButtonAction::GoToUrl { url: String::new() },
        ButtonAction::GoToDestination { anchor: 0, document: String::new(), anchor_name: String::new(), zoom },
        ButtonAction::ShowHide { targets: Vec::new() },
        ButtonAction::GoToState { object: ItemId(0), state: 0 },
        ButtonAction::GoToNextState { object: ItemId(0), wrap: false },
        ButtonAction::GoToPreviousState { object: ItemId(0), wrap: false },
        ButtonAction::GoToPreviousView,
        ButtonAction::GoToNextView,
        ButtonAction::OpenFile { path: String::new() },
        ButtonAction::ViewZoom { view: ViewZoom::default() },
    ]
}

/// The `action` param value that makes `a`.
fn action_id(a: &ButtonAction) -> &'static str {
    match a {
        ButtonAction::GoToPage { .. } => "page",
        ButtonAction::GoToFirstPage { .. } => "firstPage",
        ButtonAction::GoToLastPage { .. } => "lastPage",
        ButtonAction::GoToNextPage { .. } => "nextPage",
        ButtonAction::GoToPreviousPage { .. } => "previousPage",
        ButtonAction::GoToUrl { .. } => "url",
        ButtonAction::GoToDestination { .. } => "destination",
        ButtonAction::ShowHide { .. } => "showHide",
        ButtonAction::GoToState { .. } => "state",
        ButtonAction::GoToNextState { .. } => "nextState",
        ButtonAction::GoToPreviousState { .. } => "previousState",
        ButtonAction::GoToPreviousView => "previousView",
        ButtonAction::GoToNextView => "nextView",
        ButtonAction::OpenFile { .. } => "openFile",
        ButtonAction::ViewZoom { .. } => "viewZoom",
    }
}

/// The params `a`'s kind reads, for `button.actionKinds`.
fn action_params(a: &ButtonAction) -> &'static str {
    match a {
        ButtonAction::GoToPage { .. } => "page, zoom",
        ButtonAction::GoToFirstPage { .. }
        | ButtonAction::GoToLastPage { .. }
        | ButtonAction::GoToNextPage { .. }
        | ButtonAction::GoToPreviousPage { .. } => "zoom",
        ButtonAction::GoToUrl { .. } => "url",
        ButtonAction::GoToDestination { .. } => "anchor, document, anchorName, zoom",
        ButtonAction::ShowHide { .. } => "targets",
        ButtonAction::GoToState { .. } => "object, state",
        ButtonAction::GoToNextState { .. } | ButtonAction::GoToPreviousState { .. } => "object, wrap",
        ButtonAction::GoToPreviousView | ButtonAction::GoToNextView => "",
        ButtonAction::OpenFile { .. } => "path",
        ButtonAction::ViewZoom { .. } => "view",
    }
}

/// A param value as a message shows it: a string without its quotes.
fn shown(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

/// The item `id`, on a spread or anchored in a story.
fn find_item(d: &Document, id: ItemId) -> Option<&Item> {
    d.item(id).or_else(|| d.anchored_item(id))
}

/// Every item on document spreads, then on parent spreads, then anchored in stories, however deep in groups it is.
fn every_item(d: &Document) -> Vec<&Item> {
    let mut out = Vec::new();
    for top in d.spreads.iter().chain(&d.parents).flat_map(|sp| &sp.items) {
        top.walk(&mut |it| out.push(it));
    }
    out.extend(d.anchored_items().into_iter().map(|(_, it)| it));
    out
}

/// Changes item `id` with `f` for `cmd`, on a spread or anchored in a story, and returns how many items it changed. It is
/// an error when it changed none: `id` is gone, or anchored deeper than [`Document::update_placed_items`] goes.
fn update_item(d: &mut Document, cmd: &str, id: ItemId, mut f: impl FnMut(&mut Item)) -> Result<usize> {
    let changed = match d.item_mut(id) {
        Some(it) => {
            f(it);
            1
        }
        None => d.update_placed_items(|it| it.id == id, f),
    };
    if changed == 0 { Err(bad(cmd, format!("no object with id {} that can be changed", id.0))) } else { Ok(changed) }
}

/// The numbers taken by items named "Button N".
fn button_numbers(d: &Document) -> HashSet<u64> {
    d.placed_items().iter().filter_map(|it| it.name.strip_prefix("Button ")?.parse::<u64>().ok()).collect()
}

/// "Button N" with the first number `taken` lacks, which it then holds.
fn next_button_name(taken: &mut HashSet<u64>) -> String {
    let n = (1..).find(|n| !taken.contains(n)).unwrap_or(u64::MAX);
    taken.insert(n);
    format!("Button {n}")
}

/// `a` as item `id` holds it: an object is never its own Show/Hide target.
fn for_item(a: &ButtonAction, id: ItemId) -> ButtonAction {
    match a {
        ButtonAction::ShowHide { targets } => ButtonAction::ShowHide { targets: targets.iter().filter(|t| t.id != id).copied().collect() },
        other => other.clone(),
    }
}

/// `document`, a file a Go To Destination action names, as the action stores it: relative to the
/// folder of `this_doc` (this document's file) when both are on the same root, else as given.
pub(super) fn document_ref(document: &str, this_doc: Option<&str>) -> String {
    let target = std::path::Path::new(document);
    let dir = this_doc.and_then(|d| std::path::absolute(d).ok()).and_then(|d| d.parent().map(std::path::Path::to_path_buf));
    let Some(dir) = dir.filter(|dir| target.is_absolute() && dir.components().next() == target.components().next()) else {
        return document.to_string();
    };
    let relative = super::datamerge::relative_between(&dir, target);
    // Stored with forward slashes, which every platform's resolver reads.
    if cfg!(windows) { relative.replace('\\', "/") } else { relative }
}

/// Whether `path` names its file in full, whatever folder the document is in: an absolute path, or one that is
/// absolute on Windows (`C:\a`, `\a`) read on another system.
fn names_in_full(path: &str) -> bool {
    let drive = path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) && path.as_bytes().get(1) == Some(&b':');
    std::path::Path::new(path).is_absolute() || (!cfg!(windows) && (drive || path.starts_with('\\')))
}

/// `path`, a file that an action of a button coming into the document saved at `to_doc` names, as that document
/// stores it when the file is chosen there ([`document_ref`]). `from_dir` is the folder that a relative path names it
/// from; with none known, such a path stays as it is, and so does one an export won't write.
pub(super) fn incoming_file_ref(path: &str, from_dir: Option<&std::path::Path>, to_doc: Option<&str>) -> String {
    if !designcraft_doc::is_safe_file_path(path) || !names_in_full(path) {
        return from_dir.map_or_else(|| path.to_string(), |dir| rebase_file_ref(path, dir, to_doc));
    }
    let stored = document_ref(path, to_doc);
    if designcraft_doc::is_safe_file_path(&stored) { stored } else { path.to_string() }
}

/// `path`, a file an action names relative to the folder `from_dir`, as the document saved at
/// `to_doc` names the same file ([`document_ref`]). An absolute path, or one an export won't write,
/// stays as it is, and so does one whose rebased path an export won't write (`from_dir` on a
/// network share): stored paths pass [`designcraft_doc::is_safe_file_path`].
pub(super) fn rebase_file_ref(path: &str, from_dir: &std::path::Path, to_doc: Option<&str>) -> String {
    use std::path::{Component, PathBuf};
    if path.is_empty() || names_in_full(path) || !designcraft_doc::is_safe_file_path(path) {
        return path.to_string();
    }
    // `document_ref` compares the paths component by component, so the leading `..` steps are taken
    // here, against `from_dir`. A `..` after a folder `path` names stays: that folder may be a link,
    // and the system resolves the step from the link's target.
    let mut full = PathBuf::new();
    for c in from_dir.components() {
        match c {
            Component::ParentDir => {
                full.pop();
            }
            Component::CurDir => {}
            c => full.push(c),
        }
    }
    let mut kept = false;
    for c in std::path::Path::new(path).components() {
        match c {
            Component::ParentDir if !kept => {
                full.pop();
            }
            Component::CurDir => {}
            c => {
                kept = true;
                full.push(c);
            }
        }
    }
    let rebased = document_ref(&full.to_string_lossy(), to_doc);
    if designcraft_doc::is_safe_file_path(&rebased) { rebased } else { path.to_string() }
}

/// The folder of the file `from`, when the file `to` is in another one: relative paths that name files from it need
/// [`rebase_file_ref`] in a document saved to `to`.
pub(super) fn folder_left(from: &std::path::Path, to: &std::path::Path) -> Option<std::path::PathBuf> {
    let folder = |file: &std::path::Path| std::path::absolute(file).ok()?.parent().map(std::path::Path::to_path_buf);
    let left = folder(from)?;
    (folder(to)? != left).then_some(left)
}

/// `d`, whose button actions name files relative to the folder `from_dir`, with actions that name the same files from
/// the document file `to_doc` (`None`: by their absolute paths, for a document with no folder of its own). `None` when
/// that changes nothing.
pub(super) fn rebase_files(d: &Document, from_dir: &std::path::Path, to_doc: Option<&str>) -> Option<Document> {
    let rebased =
        |a: &ButtonAction| {
            let path = |p: &String| Some(rebase_file_ref(p, from_dir, to_doc)).filter(|new| new != p);
            match a {
                ButtonAction::GoToDestination { anchor, document, anchor_name, zoom } => path(document)
                    .map(|document| ButtonAction::GoToDestination { anchor: *anchor, document, anchor_name: anchor_name.clone(), zoom: *zoom }),
                ButtonAction::OpenFile { path: file } => path(file).map(|path| ButtonAction::OpenFile { path }),
                _ => None,
            }
        };
    let names_files = |it: &Item| it.button.iter().flat_map(|b| &b.events).flat_map(|e| &e.actions).any(|e| rebased(&e.action).is_some());
    if !d.placed_items().into_iter().any(names_files) {
        return None;
    }
    let mut out = d.clone();
    out.update_placed_items(names_files, |it| {
        for entry in it.button.iter_mut().flat_map(|b| &mut b.events).flat_map(|e| &mut e.actions) {
            if let Some(action) = rebased(&entry.action) {
                entry.action = action;
            }
        }
    });
    Some(out)
}

/// After `st`, whose file was in the folder `from_dir`, was saved to `to_doc`: the states that Undo, Redo and
/// cancelling an open change bring back name the same files from there too. A spread or story that several states
/// share is rewritten once, and they share it still.
pub(super) fn rebase_history(st: &mut DocState, from_dir: &std::path::Path, to_doc: &str) {
    let mut spreads = Rewritten::default();
    let mut stories = Rewritten::default();
    let steps = st.history.undo.iter_mut().chain(&mut st.history.redo).map(|e| &mut e.doc);
    for doc in steps.chain(st.interaction.iter_mut().map(|i| &mut i.doc)) {
        // The spreads and stories no earlier state had, rewritten in a document of their own.
        let mut fresh = (**doc).clone();
        fresh.spreads.retain(|sp| !spreads.has(sp));
        fresh.parents.retain(|sp| !spreads.has(sp));
        fresh.stories.retain(|_, story| !stories.has(story));
        let rebased = rebase_files(&fresh, from_dir, Some(to_doc));
        let now = rebased.as_ref().unwrap_or(&fresh);
        for (old, new) in fresh.spreads.iter().zip(&now.spreads).chain(fresh.parents.iter().zip(&now.parents)) {
            spreads.add(old, new);
        }
        for (old, new) in fresh.stories.values().zip(now.stories.values()) {
            stories.add(old, new);
        }
        let mut whole = (**doc).clone();
        let mut changed = false;
        for sp in whole.spreads.iter_mut().chain(&mut whole.parents) {
            changed |= spreads.put(sp);
        }
        for sid in doc.stories.iter().filter(|(_, story)| stories.changes(story)).map(|(sid, _)| *sid) {
            changed |= whole.stories.get_mut(&sid).is_some_and(|story| stories.put(story));
        }
        if changed {
            *doc = Arc::new(whole);
        }
    }
}

/// The parts of a document's states already looked at, each with what it became. Holding both keeps their addresses
/// from being used again.
struct Rewritten<T>(HashMap<*const T, (Arc<T>, Arc<T>)>);

impl<T> Default for Rewritten<T> {
    fn default() -> Self {
        Rewritten(HashMap::new())
    }
}

impl<T> Rewritten<T> {
    fn has(&self, part: &Arc<T>) -> bool {
        self.0.contains_key(&Arc::as_ptr(part))
    }

    fn add(&mut self, old: &Arc<T>, new: &Arc<T>) {
        self.0.insert(Arc::as_ptr(old), (old.clone(), new.clone()));
    }

    /// Whether `part` became another one.
    fn changes(&self, part: &Arc<T>) -> bool {
        self.0.get(&Arc::as_ptr(part)).is_some_and(|(old, new)| !Arc::ptr_eq(old, new))
    }

    /// Put what `part` became in its place. False when it stayed as it was.
    fn put(&self, part: &mut Arc<T>) -> bool {
        let changes = self.changes(part);
        if let Some((_, new)) = self.0.get(&Arc::as_ptr(part)).filter(|_| changes) {
            *part = new.clone();
        }
        changes
    }
}

/// What an action's params are read against.
struct ParseCtx<'a> {
    cmd: &'static str,
    doc: &'a Document,
    /// The file this document was saved to, if it has been.
    path: Option<&'a str>,
    /// The stored action an edit keeps the kind of without giving what it acts on (a destination, a state
    /// object or state): that stays as stored, unchecked, so an action whose anchor or object is gone can still
    /// be edited.
    kept: Option<&'a ButtonAction>,
}

impl<'a> ParseCtx<'a> {
    fn of(cmd: &'static str, st: &'a DocState) -> Self {
        ParseCtx { cmd, doc: &st.doc, path: st.path.as_deref(), kept: None }
    }
}

fn event_param(cmd: &str, p: &Value) -> Result<ButtonEvent> {
    match p.get("event") {
        None | Some(Value::Null) => Ok(ButtonEvent::ReleaseOrTap),
        Some(v) => v.as_str().and_then(ButtonEvent::from_id).ok_or_else(|| bad(cmd, format!("unknown event `{}`", shown(v)))),
    }
}

fn usize_param(cmd: &str, p: &Value, key: &str) -> Result<Option<usize>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            v.as_u64().and_then(|n| usize::try_from(n).ok()).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a whole number from 0")))
        }
    }
}

fn zoom_param(cmd: &str, p: &Value) -> Result<Zoom> {
    match p.get("zoom") {
        None | Some(Value::Null) => Ok(Zoom::Inherit),
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| bad(cmd, format!("unknown zoom `{}`", shown(v)))),
    }
}

/// Whether a Show/Hide action may name item `id`: a button or form field.
fn is_visibility_target(d: &Document, id: ItemId) -> bool {
    find_item(d, id).is_some_and(Item::is_visibility_target)
}

/// The `targets` of a Show/Hide action: buttons and form fields, each once (a later entry wins).
fn visibility_targets(cx: &ParseCtx, p: &Value) -> Result<Vec<VisibilityTarget>> {
    const NOT_A_TARGET: &str = "`targets` lists an object that is not a button or form field";
    let list = match p.get("targets") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(v) => v.as_array().ok_or_else(|| bad(cx.cmd, NOT_A_TARGET))?,
    };
    let mut out: Vec<VisibilityTarget> = Vec::new();
    for t in list {
        let id = t.get("id").and_then(Value::as_u64).map(ItemId).ok_or_else(|| bad(cx.cmd, NOT_A_TARGET))?;
        let show = match t.get("show") {
            None | Some(Value::Null) => true,
            Some(v) => v.as_bool().ok_or_else(|| bad(cx.cmd, "`targets`: `show` is true or false"))?,
        };
        if !is_visibility_target(cx.doc, id) {
            return Err(bad(cx.cmd, NOT_A_TARGET));
        }
        out.retain(|o| o.id != id);
        out.push(VisibilityTarget { id, show });
    }
    Ok(out)
}

/// The multi-state object a state action names; left out, the document's only one.
fn state_object<'a>(cx: &ParseCtx<'a>, p: &Value) -> Result<&'a Item> {
    const NOT_MULTI_STATE: &str = "`object` is not a multi-state object";
    match p.get("object") {
        None | Some(Value::Null) => match cx.doc.placed_items().into_iter().filter(|it| !it.states.is_empty()).collect::<Vec<_>>()[..] {
            [only] => Ok(only),
            [] => Err(bad(cx.cmd, "the document has no multi-state object")),
            _ => Err(bad(cx.cmd, "`object` is required: the document has several multi-state objects")),
        },
        Some(v) => {
            let id = v.as_u64().map(ItemId).ok_or_else(|| bad(cx.cmd, NOT_MULTI_STATE))?;
            find_item(cx.doc, id).filter(|it| !it.states.is_empty()).ok_or_else(|| bad(cx.cmd, NOT_MULTI_STATE))
        }
    }
}

/// `state`, by index or name, among `object`'s states (default the first).
fn state_index(cx: &ParseCtx, p: &Value, object: &Item) -> Result<usize> {
    match p.get("state") {
        None | Some(Value::Null) => Ok(0),
        Some(Value::String(name)) => object.states.iter().position(|s| s == name).ok_or_else(|| bad(cx.cmd, format!("no state `{name}`"))),
        Some(v) => {
            v.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < object.states.len()).ok_or_else(|| bad(cx.cmd, format!("no state {v}")))
        }
    }
}

/// The action the params describe; `None` for `action: none` where `default` is given (only
/// `button.set` takes one). `default` stands in for a missing `action`.
fn parse(cx: &ParseCtx, p: &Value, default: Option<&'static str>) -> Result<Option<ButtonAction>> {
    let id = cx.cmd;
    let kind = match p.get("action") {
        None | Some(Value::Null) => default.ok_or_else(|| bad(id, "`action` required"))?,
        Some(Value::String(a)) => a.as_str(),
        Some(v) => return Err(bad(id, format!("unknown action `{v}`"))),
    };
    let page = || usize_param(id, p, "page")?.ok_or_else(|| bad(id, "`page` (0-based) required"));
    Ok(Some(match kind {
        "none" if default.is_some() => return Ok(None),
        "page" => ButtonAction::GoToPage { page: page()?, zoom: zoom_param(id, p)? },
        "firstPage" => ButtonAction::GoToFirstPage { zoom: zoom_param(id, p)? },
        "lastPage" => ButtonAction::GoToLastPage { zoom: zoom_param(id, p)? },
        "nextPage" => ButtonAction::GoToNextPage { zoom: zoom_param(id, p)? },
        "previousPage" => ButtonAction::GoToPreviousPage { zoom: zoom_param(id, p)? },
        "url" => {
            let url = p.get("url").and_then(Value::as_str).ok_or_else(|| bad(id, "`url` required"))?;
            if !designcraft_doc::is_safe_link_url(url) {
                return Err(bad(id, "`url` must start with http://, https:// or mailto:"));
            }
            ButtonAction::GoToUrl { url: url.to_string() }
        }
        "destination" => {
            let zoom = zoom_param(id, p)?;
            if let Some(ButtonAction::GoToDestination { anchor, document, anchor_name, .. }) = cx.kept {
                return Ok(Some(ButtonAction::GoToDestination {
                    anchor: *anchor,
                    document: document.clone(),
                    anchor_name: anchor_name.clone(),
                    zoom,
                }));
            }
            let anchor = p.get("anchor").and_then(Value::as_u64);
            match p.get("document").and_then(Value::as_str).filter(|d| !d.is_empty()) {
                None => {
                    // Without an anchor (or with 0, which names none) the action is made broken, so a
                    // document with no anchors yet can still hold it.
                    let Some(anchor) = anchor.filter(|a| *a != 0) else {
                        return Ok(Some(ButtonAction::GoToDestination { anchor: 0, document: String::new(), anchor_name: String::new(), zoom }));
                    };
                    // Anchors resolve to a page only in top-level stories (as `button_issues` checks).
                    let name = cx.doc.stories.values().flat_map(|st| st.anchors.iter()).find(|a| a.id == anchor).map(|a| a.name.clone());
                    let name = name.ok_or_else(|| bad(id, format!("no text anchor {anchor}")))?;
                    // The name lets a copy in another document still name the destination.
                    ButtonAction::GoToDestination { anchor, document: String::new(), anchor_name: name, zoom }
                }
                Some(document) => {
                    if !designcraft_doc::is_safe_file_path(document) {
                        return Err(bad(id, "`document` must be a relative path or a local absolute path"));
                    }
                    // An empty name (a document with no anchors) makes the action broken until one is chosen.
                    let name = match p.get("anchorName") {
                        None | Some(Value::Null) => "",
                        Some(v) => v.as_str().ok_or_else(|| bad(id, "`anchorName` is the destination's name in `document`"))?,
                    };
                    ButtonAction::GoToDestination {
                        anchor: anchor.unwrap_or(0),
                        document: document_ref(document, cx.path),
                        anchor_name: name.to_string(),
                        zoom,
                    }
                }
            }
        }
        "showHide" => ButtonAction::ShowHide { targets: visibility_targets(cx, p)? },
        "state" => {
            if let Some(kept @ ButtonAction::GoToState { .. }) = cx.kept {
                return Ok(Some(kept.clone()));
            }
            let object = state_object(cx, p)?;
            ButtonAction::GoToState { object: object.id, state: state_index(cx, p, object)? }
        }
        "nextState" | "previousState" => {
            let object = match cx.kept {
                Some(ButtonAction::GoToNextState { object, .. } | ButtonAction::GoToPreviousState { object, .. }) => *object,
                _ => state_object(cx, p)?.id,
            };
            let wrap = match p.get("wrap") {
                None | Some(Value::Null) => false,
                Some(v) => v.as_bool().ok_or_else(|| bad(id, "`wrap` is true or false"))?,
            };
            if kind == "nextState" { ButtonAction::GoToNextState { object, wrap } } else { ButtonAction::GoToPreviousState { object, wrap } }
        }
        "previousView" => ButtonAction::GoToPreviousView,
        "nextView" => ButtonAction::GoToNextView,
        "openFile" => {
            let path = p.get("path").and_then(Value::as_str).filter(|path| designcraft_doc::is_safe_file_path(path));
            let path = path.ok_or_else(|| bad(id, "`path` must be a relative path or a local absolute path"))?;
            ButtonAction::OpenFile { path: path.to_string() }
        }
        "viewZoom" => ButtonAction::ViewZoom {
            view: match p.get("view") {
                None | Some(Value::Null) => ViewZoom::default(),
                Some(v) => serde_json::from_value(v.clone()).map_err(|_| bad(id, format!("unknown view `{}`", shown(v))))?,
            },
        },
        other => return Err(bad(id, format!("unknown action `{other}`"))),
    }))
}

/// [`parse`] for the commands that need an action.
fn parse_action(cx: &ParseCtx, p: &Value) -> Result<ButtonAction> {
    parse(cx, p, None)?.ok_or_else(|| bad(cx.cmd, "`action` required"))
}

/// The `id` (or `ids`), `event` and `index` params of a command that names one action, checked
/// against the document: the buttons, which all hold the same list for the event (as the panel
/// edits a selection of buttons that do; see [`shared_list`]), and that list.
fn named_action(cmd: &'static str, s: &Session, p: &Value, index_key: &str) -> Result<(Vec<ItemId>, ButtonEvent, usize, Vec<ActionEntry>)> {
    let ids = match super::ids_param(p, "ids") {
        Some(ids) if !ids.is_empty() => ids,
        Some(_) => return Err(bad(cmd, "`ids` lists no button")),
        None => vec![super::id_param(p, "id").ok_or_else(|| bad(cmd, "`id` required"))?],
    };
    let event = event_param(cmd, p)?;
    let index = usize_param(cmd, p, index_key)?.ok_or_else(|| bad(cmd, format!("`{index_key}` required")))?;
    let d = &s.doc()?.doc;
    let mut lists = Vec::with_capacity(ids.len());
    for id in &ids {
        let b = find_item(d, *id).and_then(|it| it.button.as_ref()).ok_or_else(|| bad(cmd, "no such button"))?;
        lists.push((*id, b.actions(event)));
    }
    let list = shared_list(&lists).ok_or_else(|| bad(cmd, format!("the buttons hold different `{}` lists", event.id())))?;
    if index >= list.len() {
        return Err(bad(cmd, format!("`{}` has no action {index}", event.id())));
    }
    Ok((ids, event, index, list))
}

/// The list that `lists`, each button's list with the button's id, hold in common: each button holds it with itself
/// left out of its Show/Hide targets ([`for_item`]), so a target one button leaves out is taken from another's list,
/// at its place there, and a button naming itself counts as leaving itself out. `None` when the buttons hold
/// different lists.
fn shared_list(lists: &[(ItemId, &[ActionEntry])]) -> Option<Vec<ActionEntry>> {
    let owned: Vec<(ItemId, Vec<ActionEntry>)> = lists.iter().map(|(id, list)| (*id, own_list(list, *id))).collect();
    let mut shared = owned.first()?.1.clone();
    for (_, list) in &owned {
        if list.len() != shared.len() {
            return None;
        }
        for (into, from) in shared.iter_mut().zip(list.iter()) {
            let (ButtonAction::ShowHide { targets: into }, ButtonAction::ShowHide { targets: from }) = (&mut into.action, &from.action) else {
                continue;
            };
            for (k, t) in from.iter().enumerate() {
                if into.iter().any(|x| x.id == t.id) {
                    continue;
                }
                // After the target that comes before it in `from`, which `into` holds by now; else first.
                let after = k.checked_sub(1).and_then(|before| into.iter().position(|x| Some(x.id) == from.get(before).map(|b| b.id)));
                into.insert(after.map_or(0, |i| i + 1), *t);
            }
        }
    }
    owned.iter().all(|(id, list)| own_list(&shared, *id) == *list).then_some(shared)
}

/// `list` as button `id` holds it ([`for_item`]).
fn own_list(list: &[ActionEntry], id: ItemId) -> Vec<ActionEntry> {
    list.iter().map(|e| ActionEntry { action: for_item(&e.action, id), enabled: e.enabled }).collect()
}

/// Replace the list of `event` on each of `ids` with `list(id)` (an empty list removes the event).
fn store_list(s: &mut Session, ids: &[ItemId], event: ButtonEvent, list: impl Fn(ItemId) -> Vec<ActionEntry>) -> Result<()> {
    let wanted: HashSet<ItemId> = ids.iter().copied().collect();
    s.edit(|d, _| {
        d.update_placed_items(
            |it| wanted.contains(&it.id),
            |it| {
                if let Some(b) = it.button.as_mut() {
                    b.set_actions(event, list(it.id));
                }
            },
        );
        Ok(())
    })
}

fn set_button(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "button.set";
    let ids = targets(s, p)?;
    let event = event_param(ID, p)?;
    let action = parse(&ParseCtx::of(ID, s.doc()?), p, Some("nextPage"))?;
    let wanted: HashSet<ItemId> = ids.iter().copied().collect();
    s.edit(|d, _| {
        let mut numbers = button_numbers(d);
        d.update_placed_items(
            |it| wanted.contains(&it.id),
            |it| match &action {
                // The action replaces that event's list; the other events stay.
                Some(a) => {
                    if it.name.is_empty() {
                        it.name = next_button_name(&mut numbers);
                    }
                    it.form_field = None;
                    it.button.get_or_insert_with(Button::default).set_actions(event, vec![ActionEntry::new(for_item(a, it.id))]);
                }
                None => it.button = None,
            },
        );
        Ok(json!({"buttons": ids.len()}))
    })
}

fn add_action(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "button.addAction";
    let ids = targets(s, p)?;
    let event = event_param(ID, p)?;
    let index = usize_param(ID, p, "index")?;
    let action = parse_action(&ParseCtx::of(ID, s.doc()?), p)?;
    let wanted: HashSet<ItemId> = ids.iter().copied().collect();
    s.edit(|d, _| {
        let mut numbers = button_numbers(d);
        let n = d.update_placed_items(
            |it| wanted.contains(&it.id),
            |it| {
                if it.button.is_none() && it.form_field.is_none() && it.name.is_empty() {
                    it.name = next_button_name(&mut numbers);
                }
                let b = it.button.get_or_insert_with(Button::default);
                let mut list = b.actions(event).to_vec();
                let at = index.unwrap_or(list.len()).min(list.len());
                list.insert(at, ActionEntry::new(for_item(&action, it.id)));
                b.set_actions(event, list);
            },
        );
        Ok(json!({"buttons": n}))
    })
}

fn edit_action(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "button.editAction";
    let (ids, event, index, mut list) = named_action(ID, s, p, "index")?;
    let id = ids.first().copied().ok_or_else(|| bad(ID, "`id` required"))?;
    let enabled = match p.get("enabled") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(ID, "`enabled` is true or false"))?),
    };
    let Some(entry) = list.get_mut(index) else { return Err(bad(ID, format!("`{}` has no action {index}", event.id()))) };
    let reparse = p.get("action").is_some_and(|v| !v.is_null()) || ACTION_PARAMS.iter().any(|k| p.get(*k).is_some());
    if !reparse && enabled.is_none() {
        // Nothing to change: no undo step.
        return Ok(json!({"action": entry.action}));
    }
    if reparse {
        // The action's current values, with the given params over them: a new kind keeps what
        // it shares with the old one (a page action's zoom), and `enabled` stays. Stored Show/Hide
        // targets that are gone drop out, so an edit can repair the action; given ones are checked.
        // A destination, state object or state the edit doesn't give stays as stored ([`ParseCtx::kept`]).
        let current = match &entry.action {
            ButtonAction::ShowHide { targets } => {
                let doc = &s.doc()?.doc;
                ButtonAction::ShowHide { targets: targets.iter().filter(|t| is_visibility_target(doc, t.id)).copied().collect() }
            }
            other => other.clone(),
        };
        let stored = serde_json::to_value(&current).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let mut merged = stored.clone();
        merged.remove("kind");
        merged.insert("action".into(), json!(action_id(&current)));
        for key in ACTION_PARAMS.iter().chain(&["action"]) {
            if let Some(v) = p.get(*key) {
                merged.insert((*key).to_string(), v.clone());
            }
        }
        let same_kind = p.get("action").and_then(Value::as_str).is_none_or(|a| a == action_id(&current));
        // A target the edit resends unchanged (a panel row sends the whole action) is not given:
        // parsing it again would resolve a stored anchor id afresh, after the id was reused.
        let gives_target =
            ["anchor", "document", "anchorName", "object", "state"].iter().any(|k| p.get(*k).is_some_and(|v| stored.get(*k) != Some(v)));
        let cx = ParseCtx { kept: (same_kind && !gives_target).then_some(&current), ..ParseCtx::of(ID, s.doc()?) };
        entry.action = parse_action(&cx, &Value::Object(merged))?;
    }
    if let Some(on) = enabled {
        entry.enabled = on;
    }
    let out = json!({"action": for_item(&entry.action, id)});
    // An object is never its own Show/Hide target, so each button's copy leaves itself out.
    store_list(s, &ids, event, |own| own_list(&list, own))?;
    Ok(out)
}

fn remove_action(s: &mut Session, p: &Value) -> Result<Value> {
    let (ids, event, index, mut list) = named_action("button.removeAction", s, p, "index")?;
    list.remove(index);
    store_list(s, &ids, event, |own| own_list(&list, own))?;
    Ok(Value::Null)
}

fn move_action(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "button.moveAction";
    let (ids, event, from, mut list) = named_action(ID, s, p, "from")?;
    let to = usize_param(ID, p, "to")?.ok_or_else(|| bad(ID, "`to` required"))?;
    let entry = list.remove(from);
    list.insert(to.min(list.len()), entry);
    store_list(s, &ids, event, |own| own_list(&list, own))?;
    Ok(Value::Null)
}

fn hidden_until_triggered(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "button.hiddenUntilTriggered";
    let hidden = p.get("hidden").and_then(Value::as_bool).ok_or_else(|| bad(ID, "`hidden` (true or false) required"))?;
    let ids = targets(s, p)?;
    let d = &s.doc()?.doc;
    if !ids.iter().all(|id| find_item(d, *id).is_some_and(|it| it.button.is_some() || it.form_field.is_some() || !it.states.is_empty())) {
        return Err(bad(ID, "not a button, form field or multi-state object"));
    }
    let wanted: HashSet<ItemId> = ids.into_iter().collect();
    s.edit(|d, _| {
        let n = d.update_placed_items(|it| wanted.contains(&it.id), |it| it.hidden_until_triggered = hidden);
        Ok(json!({"items": n}))
    })
}

/// `it` as `button.list` lists it, if it is a button.
fn button_entry(it: &Item) -> Option<Value> {
    let b = it.button.as_ref()?;
    let events: Vec<Value> = b
        .events
        .iter()
        .map(|e| {
            let actions: Vec<Value> = e.actions.iter().map(|a| json!({"enabled": a.enabled, "action": a.action})).collect();
            json!({"event": e.event, "actions": actions})
        })
        .collect();
    Some(json!({
        "id": it.id.0,
        "name": it.name,
        "hiddenUntilTriggered": it.hidden_until_triggered,
        "events": events,
        // The first enabled On Release or Tap / On Release action, for scripts written
        // when a button had one action.
        "action": b.release_actions().next(),
    }))
}

/// The buttons on the document's spreads, then those on parent spreads, then those anchored in text.
fn list_buttons(s: &mut Session, _: &Value) -> Result<Value> {
    let d = &s.doc()?.doc;
    Ok(Value::Array(every_item(d).into_iter().filter_map(button_entry).collect()))
}

fn action_kinds(_: &mut Session, _: &Value) -> Result<Value> {
    use ExportTarget::{Epub, EpubFixed, Html, Pdf, Preview};
    let support = |on: &dyn Fn(ExportTarget) -> bool| json!({"pdf": on(Pdf), "epub": on(Epub), "epubFixed": on(EpubFixed), "html": on(Html), "preview": on(Preview)});
    let events: Vec<Value> =
        ButtonEvent::ALL.iter().map(|e| json!({"id": e.id(), "label": e.label(), "support": support(&|t| e.supported(t))})).collect();
    let actions: Vec<Value> = kinds()
        .iter()
        .map(|a| json!({"id": action_id(a), "kind": a.kind(), "label": a.label(), "params": action_params(a), "support": support(&|t| a.supported(t))}))
        .collect();
    Ok(json!({"events": events, "actions": actions}))
}

fn list_issues(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "button.issues";
    let target: ExportTarget = match p.get("target") {
        None | Some(Value::Null) => ExportTarget::Pdf,
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| bad(ID, format!("unknown target `{}`", shown(v))))?,
    };
    let d = &s.doc()?.doc;
    let out: Vec<Value> = button_issues(d, target)
        .into_iter()
        .map(|i| {
            let name = find_item(d, i.id).map_or("", |it| it.name.as_str());
            json!({"id": i.id.0, "name": name, "event": i.event, "index": i.index, "action": i.kind, "reason": i.reason})
        })
        .collect();
    Ok(Value::Array(out))
}

/// The warnings of an export to `target`: one per enabled button action it leaves out ("Button
/// "Next": On Roll Over › Go To State is not exported to EPUB"), or one with their count when
/// there are many.
pub(crate) fn export_warnings(d: &Document, target: ExportTarget) -> Vec<String> {
    let format = match target {
        ExportTarget::Pdf => "PDF",
        ExportTarget::Epub => "reflowable EPUB",
        ExportTarget::EpubFixed => "EPUB",
        ExportTarget::Html => "HTML",
        ExportTarget::Preview => "the preview",
    };
    let issues = button_issues(d, target);
    if issues.len() >= COLLAPSE_WARNINGS_AT {
        return vec![format!("{} button actions are not exported to {format}", issues.len())];
    }
    issues
        .iter()
        .map(|i| {
            let it = find_item(d, i.id);
            let who = match it {
                Some(Item { form_field: Some(f), .. }) if !f.name.is_empty() => format!("Form field \"{}\"", f.name),
                Some(it) if !it.name.is_empty() => format!("Button \"{}\"", it.name),
                _ => format!("Button {}", i.id.0),
            };
            let label = it.and_then(|it| it.button.as_ref()).and_then(|b| b.actions(i.event).get(i.index)).map_or(i.kind, |e| e.action.label());
            let why = match i.reason {
                IssueReason::Unsupported => "",
                IssueReason::Broken => ": what it acts on is missing",
                IssueReason::Placement => ": the button, or an object it shows or hides, is on a parent page or anchored in text",
            };
            format!("{who}: {} › {label} is not exported to {format}{why}", i.event.label())
        })
        .collect()
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "button.set",
            "Convert to Button",
            ["Object", "Interactive"],
            None,
            "{ids?, event?: releaseOrTap|release|tap|click|rollOver|rollOff|focus|blur (default releaseOrTap), action: page|firstPage|lastPage|nextPage|previousPage|url|destination|showHide|state|nextState|previousState|previousView|nextView|openFile|viewZoom|none (default nextPage), page?: 0-based, zoom?: inherit|fitPage|fitWidth|fitHeight|fitVisible|actualSize, url?, anchor?: a text anchor id (anchor.list; left out, the action has no destination yet), document?: another .designcraft file, anchorName?: the destination's name in `document` (left out, none yet), targets?: [{id, show}] (buttons and form fields), object?: a multi-state object (default the only one), state?: index or name, wrap?: bool, path?: a relative or local absolute path, view?: actualSize|fitPage|fitWidth|fitVisible|singlePage|singlePageContinuous|twoUp|twoUpContinuous|rotateClockwise|rotateCounterclockwise} → {buttons} — the objects become buttons whose `event` runs this one action (its other events stay; none: no longer buttons); a button without a name is named Button N",
            has_selection,
            set_button
        ),
        cmd!("button.clear", "Convert to Object", ["Object", "Interactive"], None, "{ids?}", has_selection, |s, p| {
            s.execute("button.set", &super::with_param(p, "action", json!("none")))
        }),
        cmd!(
            "button.addAction",
            "Add Button Action",
            [],
            None,
            "{ids?, event?: as button.set (default releaseOrTap), index?: place in the event's list (default the end), action: page|firstPage|lastPage|nextPage|previousPage|url|destination|showHide|state|nextState|previousState|previousView|nextView|openFile|viewZoom, page?, zoom?, url?, anchor?, document?, anchorName?, targets?, object?, state?, wrap?, path?, view?: each as button.set} → {buttons} — adds the action to each object's event, making plain objects buttons; an object is never its own Show/Hide target",
            has_selection,
            add_action
        ),
        cmd!(
            "button.editAction",
            "Edit Button Action",
            [],
            None,
            "{id | ids: buttons that hold the same list for `event` (as a selection of them does), event?: default releaseOrTap, index: place in the event's list, action?: a new kind (it keeps `enabled`), enabled?: bool, page?, zoom?, url?, anchor?, document?, anchorName?, targets?, object?, state?, wrap?, path?, view?: each as button.set and laid over the action's current values (stored Show/Hide targets that are gone drop out)} → {action}; with nothing to change, no edit",
            super::has_doc,
            edit_action
        ),
        cmd!(
            "button.removeAction",
            "Delete Button Action",
            [],
            None,
            "{id | ids: as button.editAction, event?: default releaseOrTap, index} — an event whose list empties is removed",
            super::has_doc,
            remove_action
        ),
        cmd!(
            "button.moveAction",
            "Move Button Action",
            [],
            None,
            "{id | ids: as button.editAction, event?: default releaseOrTap, from: index, to: index (past the end: last)}",
            super::has_doc,
            move_action
        ),
        cmd!(
            "button.hiddenUntilTriggered",
            "Hidden Until Triggered",
            [],
            None,
            "{ids?, hidden: bool} → {items} — buttons, form fields and multi-state objects start hidden in interactive PDF and the preview, until a Show/Hide or state action shows them; the layout and print still draw them",
            has_selection,
            hidden_until_triggered
        ),
        cmd!(
            "form.set",
            "Convert to Form Field",
            ["Object", "Interactive"],
            None,
            "{ids?, kind: textField|checkBox|comboBox|listBox|signature, name?, value?, options?: [string], multiline?, required?, fontSize?} — interactive PDF form fields",
            has_selection,
            |s, p| {
                let ids = targets(s, p)?;
                let kind: designcraft_doc::FieldKind = serde_json::from_value(p.get("kind").cloned().unwrap_or(json!("textField")))
                    .map_err(|_| bad("form.set", "`kind`: textField|checkBox|comboBox|listBox|signature"))?;
                let p = p.clone();
                s.edit(|d, _| {
                    let mut taken: Vec<String> = every_item(d).into_iter().filter_map(|it| it.form_field.as_ref().map(|f| f.name.clone())).collect();
                    let mut written = 0;
                    for (k, id) in ids.iter().enumerate() {
                        let mut f = find_item(d, *id).and_then(|it| it.form_field.clone()).unwrap_or(designcraft_doc::FormField {
                            kind,
                            name: String::new(),
                            value: String::new(),
                            options: vec![],
                            multiline: false,
                            required: false,
                            font_size: 0.0,
                        });
                        f.kind = kind;
                        if let Some(v) = p.get("name").and_then(Value::as_str) {
                            f.name = if ids.len() > 1 { format!("{v}{}", k + 1) } else { v.to_string() };
                        }
                        if f.name.is_empty() {
                            // A unique default name.
                            let base = match kind {
                                designcraft_doc::FieldKind::TextField => "Text Field",
                                designcraft_doc::FieldKind::CheckBox => "Check Box",
                                designcraft_doc::FieldKind::ComboBox => "Combo Box",
                                designcraft_doc::FieldKind::ListBox => "List Box",
                                designcraft_doc::FieldKind::Signature => "Signature",
                            };
                            let mut n = 1;
                            while taken.contains(&format!("{base} {n}")) {
                                n += 1;
                            }
                            f.name = format!("{base} {n}");
                        }
                        taken.push(f.name.clone());
                        if let Some(v) = p.get("value").and_then(Value::as_str) {
                            f.value = v.to_string();
                        }
                        if let Some(v) = p.get("options").and_then(Value::as_array) {
                            f.options = v.iter().filter_map(Value::as_str).map(str::to_string).collect();
                        }
                        if let Some(v) = p.get("multiline").and_then(Value::as_bool) {
                            f.multiline = v;
                        }
                        if let Some(v) = p.get("required").and_then(Value::as_bool) {
                            f.required = v;
                        }
                        if let Some(v) = p.get("fontSize").and_then(Value::as_f64) {
                            f.font_size = v.max(0.0);
                        }
                        // A button's events stay: they become the field's.
                        written += update_item(d, "form.set", *id, |it| it.form_field = Some(f.clone()))?;
                    }
                    Ok(json!({"fields": written}))
                })
            }
        ),
        cmd!(
            "form.clear",
            "Convert to Object",
            [],
            None,
            "{ids?} — no longer a form field, and its button actions go too",
            has_selection,
            |s, p| {
                let ids = targets(s, p)?;
                s.edit(|d, _| {
                    for id in &ids {
                        update_item(d, "form.clear", *id, |it| {
                            it.form_field = None;
                            it.button = None;
                        })?;
                    }
                    Ok(Value::Null)
                })
            }
        ),
        cmd!(query "form.list", "Form Fields", [], None, "{} → [{id, kind, name, value, options}]", super::has_doc, |s, _| {
            let d = &s.doc()?.doc;
            Ok(Value::Array(
                every_item(d).into_iter().filter_map(|it| { let f = it.form_field.as_ref()?; Some(json!({"id": it.id.0, "kind": f.kind, "name": f.name, "value": f.value, "options": f.options})) }).collect(),
            ))
        }),
        cmd!(
            query "button.list",
            "Buttons",
            [],
            None,
            "{} → [{id, name, hiddenUntilTriggered, events: [{event, actions: [{enabled, action}]}], action: the first enabled releaseOrTap or release action, or null}]",
            super::has_doc,
            list_buttons
        ),
        cmd!(
            query "button.actionKinds",
            "Button Action Kinds",
            [],
            None,
            "{} → {events: [{id, label, support: {pdf, epub, epubFixed, html, preview}}], actions: [{id: the `action` param, kind, label, params, support}]} — what each export carries",
            super::always,
            action_kinds
        ),
        cmd!(
            query "button.issues",
            "Button Action Issues",
            [],
            None,
            "{target?: pdf|epub|epubFixed|html|preview (default pdf)} → [{id, name, event, index, action, reason: unsupported|broken|placement}] — the enabled actions that won't run there: unsupported by the target, broken (what they act on is gone), or placement (PDF: the button, or an object it shows or hides, is on a parent page or anchored in text)",
            super::has_doc,
            list_issues
        ),
        // Button preview (`crate::button_runtime`): presses run on a state beside the document.
        cmd!(
            noundo "button.press",
            "Press Button",
            [],
            None,
            "{id, event?: releaseOrTap|release|tap|click|rollOver|rollOff|focus|blur (default releaseOrTap), page?: page index the preview starts on when none is running (default 0)} → {effects: [goToPage {page, zoom} | openUrl {url} | zoom {view} | skipped {index, kind, reason}]} — runs the event's actions in the button preview; the document doesn't change",
            super::has_doc,
            press_button
        ),
        cmd!(
            query "button.previewState",
            "Button Preview State",
            [],
            None,
            "{} → {page, shown: {id: bool}, states: {id: index}, canGoBack, canGoForward}",
            super::has_doc,
            |s, _| {
                let st = s.doc()?;
                Ok(match &st.button_runtime {
                    Some(rt) => rt.snapshot(&st.doc),
                    None => crate::button_runtime::ButtonRuntime::new().snapshot(&st.doc),
                })
            }
        ),
        cmd!(
            noundo "button.resetPreview",
            "Reset Button Preview",
            [],
            None,
            "{page?: page index the preview starts on (default: the page the next button.press gives, else 0)} — the button preview goes back to the document's own state",
            super::has_doc,
            |s, p| {
                let page = preview_start_page(s, "button.resetPreview", p)?;
                s.doc_mut()?.button_runtime = page.map(crate::button_runtime::ButtonRuntime::starting_on);
                Ok(Value::Null)
            }
        ),
    ]
}

fn press_button(s: &mut crate::Session, p: &Value) -> crate::Result<Value> {
    use crate::button_runtime::ButtonRuntime;
    use designcraft_doc::{ButtonEvent, ItemId};
    const ID: &str = "button.press";
    let event: ButtonEvent = match p.get("event") {
        None | Some(Value::Null) => ButtonEvent::ReleaseOrTap,
        Some(v) => v
            .as_str()
            .and_then(ButtonEvent::from_id)
            .ok_or_else(|| super::bad(ID, format!("unknown event `{}`", v.as_str().map_or_else(|| v.to_string(), str::to_string))))?,
    };
    let id = p.get("id").and_then(Value::as_u64).map(ItemId).ok_or_else(|| super::bad(ID, "`id` required"))?;
    let start = preview_start_page(s, ID, p)?.unwrap_or(0);
    let cache = s.cache.clone();
    let st = s.doc_mut()?;
    if !find_item(&st.doc, id).is_some_and(Item::is_visibility_target) {
        return Err(super::bad(ID, "no such button"));
    }
    let doc = st.doc.clone();
    let effects = st.button_runtime.get_or_insert_with(|| ButtonRuntime::starting_on(start)).press(&doc, &cache, id, event);
    Ok(json!({"effects": effects}))
}

/// The optional `page` param of the preview commands: a page index of the active document.
fn preview_start_page(s: &crate::Session, cmd: &str, p: &Value) -> crate::Result<Option<usize>> {
    let Some(v) = p.get("page").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let pages = s.doc()?.doc.page_count();
    match v.as_u64().and_then(|n| usize::try_from(n).ok()) {
        Some(n) if n < pages => Ok(Some(n)),
        _ => Err(super::bad(cmd, format!("`page` must be a page index below {pages}"))),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    /// A `..` after a folder that is a link steps out of the link's target, not out of the link.
    #[cfg(unix)]
    #[test]
    fn a_rebased_path_through_a_linked_folder_names_the_same_file() {
        let root = std::env::temp_dir().join(format!("fnd-inter-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["a/docs", "b", "shared/sub"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("shared/x.pdf"), b"x").unwrap();
        std::os::unix::fs::symlink(root.join("shared/sub"), root.join("a/docs/link")).unwrap();
        let original = root.join("a").join("docs/link/../x.pdf");
        let dest = root.join("b/b.designcraft");
        let rebased = super::rebase_file_ref("docs/link/../x.pdf", &root.join("a"), Some(&dest.to_string_lossy()));
        let named = root.join("b").join(&rebased);
        assert_eq!(named.canonicalize().ok(), original.canonicalize().ok(), "{rebased}");
        assert!(named.exists(), "{rebased}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The paths of a button that comes in from a file made on Windows, read on another system: each names its file in
    /// full, so none is taken as relative to a folder here.
    #[cfg(not(windows))]
    #[test]
    fn windows_paths_stay_as_they_are_on_another_system() {
        for path in [r"C:\docs\x.pdf", "C:/docs/x.pdf", r"\docs\x.pdf", r"\\host\share\x.pdf", "//host/share/x.pdf"] {
            for from in [None, Some(std::path::Path::new("/home/a"))] {
                assert_eq!(super::incoming_file_ref(path, from, Some("/home/b/b.designcraft")), path, "from {from:?}");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_path_that_comes_in_is_relative_on_the_same_drive_and_full_on_another() {
        let to = Some(r"C:\work\b\b.designcraft");
        for (path, from, stored) in [
            (r"C:\work\a\x.pdf", None, "../a/x.pdf"),
            (r"C:\work\b\docs\x.pdf", None, "docs/x.pdf"),
            (r"D:\a\x.pdf", None, r"D:\a\x.pdf"),
            ("x.pdf", None, "x.pdf"),
            ("x.pdf", Some(r"C:\work\a"), "../a/x.pdf"),
        ] {
            assert_eq!(super::incoming_file_ref(path, from.map(std::path::Path::new), to), stored, "{path} from {from:?}");
        }
        let other = super::incoming_file_ref("x.pdf", Some(std::path::Path::new(r"D:\a")), to);
        assert_eq!(std::path::Path::new(&other), std::path::Path::new(r"D:\a\x.pdf"));
    }

    /// A relative path pasted from a document saved on a network share keeps its relative form:
    /// rebased onto the share it would name a host, which a stored path may not.
    #[test]
    fn a_path_rebased_onto_a_network_share_stays_relative() {
        let rebased = super::rebase_file_ref("x.pdf", std::path::Path::new(r"\\server\share\docs"), None);
        assert!(designcraft_doc::is_safe_file_path(&rebased), "{rebased}");
        assert_eq!(rebased, "x.pdf");
    }

    #[test]
    fn buttons_become_pdf_links() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [72, 72, 200, 120]})).unwrap()["id"].clone();
        s.execute("button.set", &json!({"ids": [id], "action": "lastPage"})).unwrap();
        assert_eq!(s.execute("button.list", &json!({})).unwrap()[0]["action"]["kind"], "goToLastPage");
        let links = |s: &mut Session| {
            let r = s.execute("file.exportPdf", &json!({})).unwrap();
            let bytes = super::super::file::base64_decode(r["base64"].as_str().unwrap());
            String::from_utf8_lossy(&bytes).matches("/Link").count()
        };
        let with = links(&mut s);
        s.execute("button.clear", &json!({"ids": [id]})).unwrap();
        assert!(with > links(&mut s), "the button exports a link annotation");
        // Form fields: a text field and a check box become AcroForm widgets.
        let t = s.execute("frame.create", &json!({"rect": [72, 300, 300, 330]})).unwrap()["id"].clone();
        let c = s.execute("frame.create", &json!({"rect": [72, 350, 90, 368]})).unwrap()["id"].clone();
        s.execute("form.set", &json!({"ids": [t], "kind": "textField", "name": "Your name", "value": "Ada"})).unwrap();
        s.execute("form.set", &json!({"ids": [c], "kind": "checkBox", "value": "On"})).unwrap();
        assert_eq!(s.execute("form.list", &json!({})).unwrap().as_array().unwrap().len(), 2);
        let r = s.execute("file.exportPdf", &json!({})).unwrap();
        let bytes = super::super::file::base64_decode(r["base64"].as_str().unwrap());
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/AcroForm<</Fields[") && text.contains("/FT/Tx") && text.contains("(Your name)") && text.contains("/AS/On"), "fields");
        assert_eq!(designcraft_render::pdf_page_count(&bytes), Some(3), "the update still reads");
        assert!(s.execute("button.list", &json!({})).unwrap().as_array().unwrap().is_empty());
    }

    /// Viewers fill every field of one name together, so a copy that kept its name was linked to the original in
    /// the exported PDF.
    #[test]
    fn copies_of_a_form_field_get_names_of_their_own() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [72, 72, 200, 120]})).unwrap()["id"].clone();
        s.execute("form.set", &json!({"ids": [id], "kind": "textField", "name": "Email"})).unwrap();
        s.execute("selection.set", &json!({"ids": [id]})).unwrap();
        s.execute("edit.duplicate", &json!({})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        s.execute("edit.stepAndRepeat", &json!({"count": 2, "dx": 150, "dy": 0})).unwrap();
        let names: Vec<String> =
            s.execute("form.list", &json!({})).unwrap().as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names.len(), 5);
        assert_eq!(names.iter().collect::<std::collections::HashSet<_>>().len(), names.len(), "{names:?}");
        assert!(names.contains(&"Email".to_string()), "the original keeps its name: {names:?}");
    }

    /// Fields linked on purpose by one name are copied as a linked pair: the copies share one new name.
    #[test]
    fn copies_of_fields_that_share_a_name_share_a_new_name() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 200, 120]})).unwrap()["id"].clone();
        let b = s.execute("frame.create", &json!({"rect": [72, 150, 200, 198]})).unwrap()["id"].clone();
        for id in [&a, &b] {
            s.execute("form.set", &json!({"ids": [id], "kind": "textField", "name": "Email"})).unwrap();
        }
        s.execute("selection.set", &json!({"ids": [a, b]})).unwrap();
        s.execute("edit.duplicate", &json!({})).unwrap();
        let mut names: Vec<String> =
            s.execute("form.list", &json!({})).unwrap().as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect();
        names.sort();
        assert_eq!(names, ["Email", "Email", "Email 2", "Email 2"]);
    }

    #[test]
    fn duplicate_layer_renames_copied_form_fields() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [72, 72, 200, 120]})).unwrap()["id"].clone();
        s.execute("form.set", &json!({"ids": [id], "kind": "textField", "name": "Email"})).unwrap();
        let layer_id = s.doc().unwrap().doc.default_layer().0;
        s.execute("layer.duplicate", &json!({"id": layer_id})).unwrap();
        let mut names: Vec<String> =
            s.execute("form.list", &json!({})).unwrap().as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect();
        names.sort();
        assert_eq!(names, ["Email", "Email 2"]);
    }

    #[test]
    fn a_copied_field_name_counts_on_from_its_number() {
        let taken: std::collections::HashSet<String> = ["text_1", "text_2", "Name"].map(String::from).into();
        assert_eq!(super::super::object::unique_field_name("text_1", &taken), "text_3");
        assert_eq!(super::super::object::unique_field_name("Name", &taken), "Name 2");
        assert_eq!(super::super::object::unique_field_name("Fresh", &taken), "Fresh");
    }

    #[test]
    fn a_copied_field_name_at_the_counter_limit_still_gets_a_free_name() {
        let name = "text_18446744073709551615";
        let taken: std::collections::HashSet<String> = [name].map(String::from).into();
        let new = super::super::object::unique_field_name(name, &taken);
        assert!(!taken.contains(&new));
    }

    #[test]
    fn buttons_refuse_non_web_schemes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [72, 72, 200, 120]})).unwrap()["id"].clone();
        for bad in ["javascript:alert(1)", "file:///etc/passwd", "\\\\attacker\\share"] {
            let e = s.execute("button.set", &json!({"ids": [id.clone()], "action": "url", "url": bad})).expect_err("refused").to_string();
            assert!(e.contains("http://"), "{bad}: {e}");
        }
        s.execute("button.set", &json!({"ids": [id], "action": "url", "url": "https://example.com"})).unwrap();
    }
}
