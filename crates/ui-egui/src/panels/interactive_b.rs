//! The framework forms of the Interactive panels from Object States to Track Changes.
//!
//! Each panel draws only framework components and collects its commands while drawing; they run once the pass
//! has drawn, so the engine, the selection and Undo see the commands each panel ran.

use super::{InteractiveDraft, InteractiveFields, LIQUID_RULES, ask_then_run, liquid_rule_label, object_based, track_identity, track_row_name};
use crate::DesignApp;
use craft_behavior::ColumnWidth;
use craft_behavior::{ColumnKey, DisplayOrder, EditEvent, ItemSource, Selection};
use craft_behavior::{Flow, Metrics, Sense};
use craft_theme::ControlSize;
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::choice::{Checkbox, Radio, RadioGroup};
use craft_ui_widgets::contract::{
    Bind, CollectionEvent, ColumnSpec, Common, Component, Cx, Entry, MeasureCx, NoValue, Outcome, PaintUi, Pointer as _, Politeness, PopupKind,
    Props as _, ReorderRule, Role, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, Styled as _, ToggleColumn,
    Trigger, announce,
};
use craft_ui_widgets::display::{Divider, Shade, Text};
use craft_ui_widgets::layout::{GridFit, RowAlign};
use craft_ui_widgets::layout_components::{Grid, Row, Stack};
use craft_ui_widgets::list::{List, ListRow, ToggleCell, ToggleState};
use craft_ui_widgets::menu::{Menu, MenuItem};
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::primitives::{Span, TextRun, Wrap};
use craft_ui_widgets::runtime::env::Label;
use craft_ui_widgets::style::{ComponentStyle, FocusLook, Stateful, States, StyleColor, StyleCx};
use craft_ui_widgets::style::{TypeRole, Variant};
use craft_ui_widgets::text::{NumberField, TextField};
use designcraft_doc::{ActionEntry, ButtonAction, ButtonEvent, ExportTarget, IssueReason, ItemId, ViewZoom, VisibilityTarget, Zoom};
use egui::Ui;
use egui::{Key, Modifiers};
use serde_json::{Value, json};
use std::sync::Arc;

/// The check boxes of a constraint group stand in two aligned columns: the second starts at the panel's middle, not
/// right after the first caption.
const CONSTRAINT_COLUMNS: [ColumnWidth; 2] = [ColumnWidth::Fixed(100.0), ColumnWidth::Content];

/// The room a long list gets before it scrolls.
const LIST_ROOM: f32 = 260.0;

/// `text` in the interface language.
fn tr(app: &DesignApp, text: &str) -> String {
    crate::i18n::tr(&app.ui.language, text).to_string()
}

/// A line of small muted text across the width of its column: a hint under the controls.
fn hint(ui: &mut Ui, salt: &'static str, text: String) {
    Text::new(text).id_salt(salt).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
}

/// A caption over the controls it names, in the case it is written in (`SectionCaption` would set it in capitals).
fn caption(ui: &mut Ui, salt: impl std::hash::Hash + std::fmt::Debug, text: String) {
    Text::new(text).id_salt(salt).role(TypeRole::Label).show(ui);
}

/// A push button as wide as its label; it reports a click only where the panel may edit.
fn action_button(ui: &mut Ui, controls: &InteractiveFields, key: &str, label: &str, enabled: bool, small: bool) -> bool {
    let enabled = enabled && InteractiveFields::editable(ui);
    let button = Button::new(label.to_owned()).id(controls.id(key)).enabled(enabled);
    let button = if small { button.size(ControlSize::Sm) } else { button };
    button.show(ui).clicked() && enabled
}

/// A menu of `options` named `name`: the option committed this pass, if it is not a refused one.
fn choice(ui: &mut Ui, controls: &InteractiveFields, key: &str, name: &str, current: usize, options: &[String]) -> Option<usize> {
    let enabled = InteractiveFields::editable(ui);
    let entries: Vec<_> = options.iter().enumerate().map(|(i, label)| Entry::new(i, label.clone())).collect();
    let out = Select::new(name.to_owned(), Bind::given(current), &entries).id(controls.id(key)).enabled(enabled).sizing(Sizing::FillWidth).show(ui);
    out.events.committed().copied().filter(|i| enabled && *i < options.len())
}

/// A text field over a draft; it reports where its edit ends. Enter, Tab and Escape end the draft without a
/// rollback, as the text editor it replaces did.
fn text_field(ui: &mut Ui, controls: &InteractiveFields, key: &str, name: &str, draft: &mut String) -> bool {
    let enabled = InteractiveFields::editable(ui);
    let out = TextField::new(name.to_owned(), Bind::given(draft.clone()))
        .id(controls.id(key))
        .enabled(enabled)
        .limit(None::<usize>)
        .keeps_on_escape()
        .sizing(Sizing::FillWidth)
        .show(ui);
    if enabled && let Some(value) = out.value() {
        *draft = value.clone();
    }
    enabled && out.events.committed().is_some()
}

/// A check box at `id`; it reports a toggle only where the panel may edit.
fn check_at(ui: &mut Ui, id: egui::Id, name: &str, value: &mut bool, enabled: bool) -> bool {
    let enabled = enabled && InteractiveFields::editable(ui);
    let before = *value;
    Checkbox::new(Bind::bound(value)).id(id).label(name.to_owned()).enabled(enabled).show(ui);
    enabled && *value != before
}

/// Object States: the states of the selected multi-state object, one to show, and Release to Objects.
pub(super) fn states(app: &mut DesignApp, ui: &mut Ui) {
    let n = app.session.active().map_or(0, |d| d.selection.items.len());
    let info = app.session.execute("states.list", &json!({})).ok();
    let list = info.as_ref().and_then(|i| i["states"].as_array().cloned()).unwrap_or_default();
    let controls = InteractiveFields::new(app, ui, ("states", list.iter().map(|v| v.as_str().unwrap_or("")).collect::<Vec<_>>()));
    let active = info.as_ref().and_then(|i| i["active"].as_u64()).unwrap_or(0) as usize;
    let (empty, create_label, group, release_label) = (
        tr(app, "Select two or more objects (or a group) to make a multi-state object."),
        tr(app, "Convert Selection to Multi-State Object"),
        tr(app, "Object States"),
        tr(app, "Release to Objects"),
    );
    let (mut create, mut picked, mut release) = (false, None, false);
    Stack::new().id_salt("interactive_states").fill_width().show(ui, |ui, _| {
        if list.is_empty() {
            hint(ui, "states_empty", empty.clone());
            create = action_button(ui, &controls, "create", &create_label, n > 0, false);
            return;
        }
        let out = RadioGroup::new(group.clone(), Bind::given(active)).id(controls.id("states")).enabled(InteractiveFields::editable(ui)).show(
            ui,
            |ui, _| {
                Stack::new().id_salt("states_list").show(ui, |ui, _| {
                    for (i, state) in list.iter().enumerate() {
                        let name = format!("{group}: {} ({})", state.as_str().unwrap_or(""), i + 1);
                        Radio::new(i).id(controls.id("state").with(i)).label(name).show(ui);
                    }
                });
            },
        );
        picked = out.output.events.committed().copied();
        Divider::horizontal().show(ui);
        release = action_button(ui, &controls, "release", &release_label, true, true);
    });
    if create && let Err(e) = app.run("states.create", json!({})) {
        app.status_error("Object States", e);
    }
    if let Some(i) = picked.filter(|i| *i < list.len() && InteractiveFields::editable(ui)) {
        let _ = app.run("states.show", json!({"index": i}));
    }
    if release {
        let _ = app.run("states.release", json!({}));
    }
}

/// The column of an action row's check box: whether the action runs.
const ACTION_ON: ColumnKey = ColumnKey::new("on");
/// The column of an action row's caption.
const ACTION_NAME: ColumnKey = ColumnKey::new("name");

/// What "Check actions for" can name: the menu label, and the short name the row markers use.
const TARGETS: [(ExportTarget, &str, &str); 5] = [
    (ExportTarget::Pdf, "Interactive PDF", "PDF"),
    (ExportTarget::Epub, "Reflowable EPUB", "EPUB"),
    (ExportTarget::EpubFixed, "Fixed Layout EPUB", "EPUB"),
    (ExportTarget::Html, "HTML", "HTML"),
    (ExportTarget::Preview, "Preview", "Preview"),
];

const ZOOMS: [(Zoom, &str); 6] = [
    (Zoom::Inherit, "Inherit Zoom"),
    (Zoom::FitPage, "Fit Page"),
    (Zoom::FitWidth, "Fit Width"),
    (Zoom::FitHeight, "Fit Height"),
    (Zoom::FitVisible, "Fit Visible"),
    (Zoom::ActualSize, "Actual Size"),
];

const VIEWS: [(ViewZoom, &str); 10] = [
    (ViewZoom::ActualSize, "Actual Size"),
    (ViewZoom::FitPage, "Fit Page"),
    (ViewZoom::FitWidth, "Fit Width"),
    (ViewZoom::FitVisible, "Fit Visible"),
    (ViewZoom::SinglePage, "Single Page"),
    (ViewZoom::SinglePageContinuous, "Single Page Continuous"),
    (ViewZoom::TwoUp, "Two-Up"),
    (ViewZoom::TwoUpContinuous, "Two-Up Continuous"),
    (ViewZoom::RotateClockwise, "Rotate Clockwise"),
    (ViewZoom::RotateCounterclockwise, "Rotate Counterclockwise"),
];

/// The action kinds of the "+" menu in menu order, each by its `action` param with a sample of the kind: the model
/// gives the sample's label and support.
fn action_kinds() -> [(&'static str, ButtonAction); 15] {
    use ButtonAction as B;
    let zoom = Zoom::Inherit;
    let object = ItemId(0);
    [
        ("page", B::GoToPage { page: 0, zoom }),
        ("firstPage", B::GoToFirstPage { zoom }),
        ("lastPage", B::GoToLastPage { zoom }),
        ("nextPage", B::GoToNextPage { zoom }),
        ("previousPage", B::GoToPreviousPage { zoom }),
        ("url", B::GoToUrl { url: String::new() }),
        ("destination", B::GoToDestination { anchor: 0, document: String::new(), anchor_name: String::new(), zoom }),
        ("showHide", B::ShowHide { targets: Vec::new() }),
        ("state", B::GoToState { object, state: 0 }),
        ("nextState", B::GoToNextState { object, wrap: false }),
        ("previousState", B::GoToPreviousState { object, wrap: false }),
        ("previousView", B::GoToPreviousView),
        ("nextView", B::GoToNextView),
        ("openFile", B::OpenFile { path: String::new() }),
        ("viewZoom", B::ViewZoom { view: ViewZoom::FitPage }),
    ]
}

/// The `action` param that names `a`'s kind.
fn action_param(a: &ButtonAction) -> &'static str {
    use ButtonAction as B;
    match a {
        B::GoToPage { .. } => "page",
        B::GoToFirstPage { .. } => "firstPage",
        B::GoToLastPage { .. } => "lastPage",
        B::GoToNextPage { .. } => "nextPage",
        B::GoToPreviousPage { .. } => "previousPage",
        B::GoToUrl { .. } => "url",
        B::GoToDestination { .. } => "destination",
        B::ShowHide { .. } => "showHide",
        B::GoToState { .. } => "state",
        B::GoToNextState { .. } => "nextState",
        B::GoToPreviousState { .. } => "previousState",
        B::GoToPreviousView => "previousView",
        B::GoToNextView => "nextView",
        B::OpenFile { .. } => "openFile",
        B::ViewZoom { .. } => "viewZoom",
    }
}

/// Every param of `a`, as the commands that take an action read them.
fn action_params(a: &ButtonAction) -> serde_json::Map<String, Value> {
    use ButtonAction as B;
    let kind = action_param(a);
    let v = match a {
        B::GoToPage { page, zoom } => json!({"action": kind, "page": page, "zoom": zoom}),
        B::GoToFirstPage { zoom } | B::GoToLastPage { zoom } | B::GoToNextPage { zoom } | B::GoToPreviousPage { zoom } => {
            json!({"action": kind, "zoom": zoom})
        }
        B::GoToUrl { url } => json!({"action": kind, "url": url}),
        B::GoToDestination { anchor, document, anchor_name, zoom } => {
            json!({"action": kind, "anchor": anchor, "document": document, "anchorName": anchor_name, "zoom": zoom})
        }
        B::ShowHide { targets } => json!({"action": kind, "targets": targets}),
        B::GoToState { object, state } => json!({"action": kind, "object": object.0, "state": state}),
        B::GoToNextState { object, wrap } | B::GoToPreviousState { object, wrap } => json!({"action": kind, "object": object.0, "wrap": wrap}),
        B::GoToPreviousView | B::GoToNextView => json!({"action": kind}),
        B::OpenFile { path } => json!({"action": kind, "path": path}),
        B::ViewZoom { view } => json!({"action": kind, "view": view}),
    };
    match v {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    }
}

/// The last part of a file path, or the path when it has none.
fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_owned(), |name| name.to_string_lossy().into_owned())
}

/// `path` as a path to open: a relative one is taken from the folder of `doc_path`, the document's own file.
fn resolve_path(doc_path: Option<&str>, path: &str) -> String {
    let p = std::path::Path::new(path);
    if p.is_absolute() {
        return path.to_owned();
    }
    doc_path.and_then(|d| std::path::Path::new(d).parent()).map_or_else(|| path.to_owned(), |dir| dir.join(p).to_string_lossy().into_owned())
}

/// The text anchors `anchor.list` returns, as id and name.
fn anchor_rows(list: &Value) -> Vec<(u64, String)> {
    list.as_array().into_iter().flatten().filter_map(|a| Some((a["id"].as_u64()?, a["name"].as_str().unwrap_or("").to_owned()))).collect()
}

/// The text anchors of the document file at `path`, none when it can't be read. They are read once per version of
/// the file (its modification time), not on every pass, so a save there or the file appearing reads them again.
fn other_document_anchors(app: &mut DesignApp, ui: &Ui, path: &str) -> Vec<(u64, String)> {
    let modified = designcraft_engine::io::metadata(path).and_then(|m| m.modified()).ok();
    let cache = ui.make_persistent_id(("interactive-button-anchors", path, modified));
    if let Some(list) = ui.data(|d| d.get_temp::<Vec<(u64, String)>>(cache)) {
        return list;
    }
    let list = app.session.execute("anchor.list", &json!({"path": path})).map(|v| anchor_rows(&v)).unwrap_or_default();
    ui.data_mut(|d| d.insert_temp(cache, list.clone()));
    list
}

/// Where focus goes on the pass after an add, a move or a delete.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PendingFocus {
    /// The action list, with the row at this index as its lead.
    Row(usize),
    /// The "+" button: nothing followed the deleted row.
    Add,
}

/// What the Buttons section asks for once the pass has drawn.
enum ActionEdit {
    Event(ButtonEvent),
    Target(ExportTarget),
    Select(Option<usize>),
    /// The "+" menu's kind, by its `action` param.
    Add(&'static str),
    Remove(usize),
    Move(usize, usize),
    Toggle(usize, bool),
    /// The row's action with new params.
    Change(usize, ButtonAction),
    /// Destination › Document: another document's path, or `None` to choose one in a file dialog. The zoom stays.
    Document(usize, Option<String>, Zoom),
    /// Open File › Choose…: the row, or `None` for a new action.
    ChooseFile(Option<usize>),
    Hidden(bool),
}

/// The ids and UI state keys of the Buttons section.
struct ActionIds {
    event: egui::Id,
    list: egui::Id,
    add: egui::Id,
    remove: egui::Id,
    up: egui::Id,
    down: egui::Id,
    hidden: egui::Id,
    target: egui::Id,
    /// UI state: the chosen event of this item.
    event_state: egui::Id,
    /// UI state: the selected row of this item's event.
    row_state: egui::Id,
    /// UI state: the export target the markers check.
    target_state: egui::Id,
    /// UI state: where focus goes on the next pass.
    focus_state: egui::Id,
    /// UI state: the action list's widget id and whether it had focus on the last pass.
    list_state: egui::Id,
    /// UI state: the document, item, event and action count the last pass ended with.
    seen_state: egui::Id,
}

/// What the Buttons section shows for the first selected object.
struct ActionsView {
    item: ItemId,
    /// `item` and the other selected buttons whose list for `event` is the one shown: a list edit
    /// changes them together, as Add puts its action on every selected object.
    peers: Vec<ItemId>,
    uid: u64,
    doc: Arc<designcraft_doc::Document>,
    doc_path: Option<String>,
    event: ButtonEvent,
    /// The number of actions of each event, in `ButtonEvent::ALL` order.
    counts: [usize; 8],
    rows: Vec<ActionEntry>,
    captions: Vec<String>,
    /// Each row's accessible name: "{label}, {n} of {m}, {on|off}" and its marker.
    names: Vec<String>,
    markers: Vec<Option<String>>,
    /// Why each row won't run in the export target, if it won't.
    reasons: Vec<Option<IssueReason>>,
    selected: Option<usize>,
    target: ExportTarget,
    /// Hidden Until Triggered, for a button or form field.
    hidden: Option<bool>,
    focus: Option<PendingFocus>,
    /// Every other button and form field, with "name (Page n)".
    show_hide: Vec<(ItemId, String)>,
    /// The multi-state objects: id, name and state names.
    multi: Vec<(ItemId, String, Vec<String>)>,
    /// This document's text anchors.
    anchors: Vec<(u64, String)>,
    /// The other open documents that have a file.
    documents: Vec<String>,
    /// The anchors of the other document the selected Go To Destination names.
    other_anchors: Vec<(u64, String)>,
    ids: ActionIds,
    /// The ids of the selected action's settings: they belong to its event, row and kind.
    settings: InteractiveFields,
}

/// The rows of the action list, keyed by index.
struct ActionRows {
    enabled: Vec<bool>,
}

impl DisplayOrder<usize> for ActionRows {
    fn len(&self) -> usize {
        self.enabled.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.enabled.len()).then_some(*key)
    }
}

impl ItemSource<usize> for ActionRows {
    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        *column == ACTION_ON && self.enabled.get(at).copied().unwrap_or(false)
    }
}

/// A finished edit of a collection: its value once set or committed.
fn settled<T>(edit: EditEvent<T>) -> Option<T> {
    match edit {
        EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } => Some(after),
        _ => None,
    }
}

/// A menu of `options` named `name` at `id`: the option committed this pass when it differs from `current`. With
/// `current` out of range the menu shows `placeholder`.
fn select_at(ui: &mut Ui, id: egui::Id, name: &str, current: usize, options: &[String], placeholder: Option<String>) -> Option<usize> {
    let enabled = InteractiveFields::editable(ui);
    let entries: Vec<_> = options.iter().enumerate().map(|(i, label)| Entry::new(i, label.clone())).collect();
    let select = Select::new(name.to_owned(), Bind::given(current), &entries).id(id).enabled(enabled).sizing(Sizing::FillWidth);
    let select = match placeholder {
        Some(text) => select.placeholder(text),
        None => select,
    };
    let out = select.show(ui);
    out.events.committed().copied().filter(|i| enabled && *i < options.len() && *i != current)
}

/// The caption of an action row: its label and what it acts on ("Go To Page 3").
fn action_caption(app: &DesignApp, v: &ActionsView, a: &ButtonAction) -> String {
    use ButtonAction as B;
    let label = tr(app, a.label());
    match a {
        B::GoToPage { page, .. } => format!("{label} {}", page + 1),
        B::GoToUrl { url } if !url.is_empty() => format!("{label} {url}"),
        B::GoToDestination { anchor, document, anchor_name, .. } => {
            let name =
                if document.is_empty() { v.anchors.iter().find(|(id, _)| id == anchor).map(|(_, n)| n.clone()) } else { Some(anchor_name.clone()) };
            match name.filter(|n| !n.is_empty()) {
                Some(name) => format!("{label} {name}"),
                None => label,
            }
        }
        B::ShowHide { targets } => {
            let n = targets.len();
            let count = tr(app, if n == 1 { "{n} object" } else { "{n} objects" }).replace("{n}", &n.to_string());
            format!("{label} ({count})")
        }
        B::GoToState { object, state } => match v.multi.iter().find(|m| m.0 == *object).and_then(|m| m.2.get(*state)) {
            Some(name) => format!("{label} {name}"),
            None => label,
        },
        B::OpenFile { path } if !path.is_empty() => format!("{label} {}", file_name(path)),
        B::ViewZoom { view } => match VIEWS.iter().find(|(z, _)| z == view) {
            Some((_, name)) => format!("{label}: {}", tr(app, name)),
            None => label,
        },
        _ => label,
    }
}

/// The short name of an export target in row markers ("PDF").
fn target_short(target: ExportTarget) -> &'static str {
    TARGETS.iter().find(|t| t.0 == target).map_or("PDF", |t| t.2)
}

/// Reads what the Buttons section shows for item `id`, with the edits the keys of the focused action list ask for
/// (Alt+Up, Alt+Down, Space). They are taken before the list draws, so it doesn't read them as its own.
fn actions_view(app: &mut DesignApp, ui: &Ui, id: ItemId) -> Option<(ActionsView, Vec<ActionEdit>)> {
    let (uid, doc, doc_path) = app.session.active().map(|d| (d.uid, d.doc.clone(), d.path.clone()))?;
    let base = ui.make_persistent_id(("interactive-button-actions", uid, id.0));
    let ids = ActionIds {
        event: base.with("event"),
        list: base.with("list"),
        add: base.with("add"),
        remove: base.with("remove"),
        up: base.with("up"),
        down: base.with("down"),
        hidden: base.with("hidden"),
        target: ui.make_persistent_id("interactive-button-target"),
        event_state: base.with("event-state"),
        row_state: base.with("row-state"),
        target_state: ui.make_persistent_id("interactive-button-target-state"),
        focus_state: ui.make_persistent_id("interactive-button-focus"),
        list_state: ui.make_persistent_id("interactive-button-list"),
        seen_state: ui.make_persistent_id("interactive-button-seen"),
    };
    let event = ui.data(|d| d.get_temp::<ButtonEvent>(ids.event_state)).unwrap_or(ButtonEvent::ReleaseOrTap);
    let row_state = ids.row_state.with(event.id());
    let ids = ActionIds { row_state, ..ids };
    let target = ui.data(|d| d.get_temp::<ExportTarget>(ids.target_state)).unwrap_or(ExportTarget::Pdf);
    let item = doc.item(id)?;
    let button = item.button.clone().unwrap_or_default();
    let mut counts = [0; 8];
    for (count, e) in counts.iter_mut().zip(ButtonEvent::ALL) {
        *count = button.actions(e).len();
    }
    let rows = button.actions(event).to_vec();
    let others = app.session.active().map(|d| d.selection.items.clone()).unwrap_or_default();
    let same_list = |i: &ItemId| *i != id && doc.item(*i).and_then(|it| it.button.as_ref()).is_some_and(|b| b.actions(event) == rows.as_slice());
    let peers: Vec<ItemId> = std::iter::once(id).chain(others.into_iter().filter(same_list)).collect();
    let selected = ui.data(|d| d.get_temp::<usize>(ids.row_state)).filter(|i| *i < rows.len()).or((!rows.is_empty()).then_some(0));
    let hidden = (item.button.is_some() || item.form_field.is_some()).then_some(item.hidden_until_triggered);
    let focus = ui.data(|d| d.get_temp::<PendingFocus>(ids.focus_state));
    let list_focused = ui.data(|d| d.get_temp::<(egui::Id, bool)>(ids.list_state)).is_some_and(|(_, focused)| focused);

    let mut show_hide = Vec::new();
    let mut multi = Vec::new();
    // Items anchored in text are targets too, as the commands take them.
    let anchored = doc.anchored_items().into_iter().map(|(_, it)| it);
    for other in doc.all_items().into_iter().filter_map(|i| doc.item(i)).chain(anchored) {
        let name = if other.name.is_empty() { format!("{} {}", tr(app, "Object"), other.id.0) } else { other.name.clone() };
        if other.id != id && (other.button.is_some() || other.form_field.is_some()) {
            let page = doc.page_of_placed_item(other.id).map(|p| doc.page_name(p)).unwrap_or_default();
            show_hide.push((other.id, format!("{name} ({} {page})", tr(app, "Page"))));
        }
        if !other.states.is_empty() {
            let name =
                if other.name.is_empty() { tr(app, "Multi-State Object {id}").replace("{id}", &other.id.0.to_string()) } else { other.name.clone() };
            multi.push((other.id, name, other.states.clone()));
        }
    }
    let anchors = app.session.execute("anchor.list", &json!({})).map(|v| anchor_rows(&v)).unwrap_or_default();
    let documents: Vec<String> = app.session.documents().iter().filter(|d| d.uid != uid).filter_map(|d| d.path.clone()).collect();
    // A path the export won't write (a network share or URL) is not read either: the row shows a missing target.
    let other = selected.and_then(|i| match &rows.get(i)?.action {
        ButtonAction::GoToDestination { document, .. } if !document.is_empty() && designcraft_doc::is_safe_file_path(document) => {
            Some(resolve_path(doc_path.as_deref(), document))
        }
        _ => None,
    });
    let other_anchors = other.map(|path| other_document_anchors(app, ui, &path)).unwrap_or_default();

    let editable = InteractiveFields::editable(ui);
    // A change made elsewhere (a script, Undo) while focus is away from the list is said through the live region.
    if editable
        && let Some((u, i, e, n)) = ui.data(|d| d.get_temp::<(u64, u64, ButtonEvent, usize)>(ids.seen_state))
        && (u, i, e) == (uid, id.0, event)
        && n != rows.len()
    {
        let message = tr(app, if rows.len() < n { "Action deleted" } else { "Action added" });
        announce(ui.ctx(), message, Politeness::Polite);
    }
    let mut keyed = Vec::new();
    if editable
        && list_focused
        && let Some(i) = selected
    {
        if i > 0 && ui.input_mut(|input| input.consume_key(Modifiers::ALT, Key::ArrowUp)) {
            keyed.push(ActionEdit::Move(i, i - 1));
        } else if i + 1 < rows.len() && ui.input_mut(|input| input.consume_key(Modifiers::ALT, Key::ArrowDown)) {
            keyed.push(ActionEdit::Move(i, i + 1));
        } else if ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Space)) {
            keyed.push(ActionEdit::Toggle(i, !rows[i].enabled));
        }
    }
    let kind = selected.and_then(|i| rows.get(i)).map(|r| action_param(&r.action));
    let settings = InteractiveFields::new(app, ui, ("button-action", id.0, event.id(), selected, kind));
    let mut v = ActionsView {
        item: id,
        peers,
        uid,
        doc: doc.clone(),
        doc_path,
        event,
        counts,
        rows,
        captions: Vec::new(),
        names: Vec::new(),
        markers: Vec::new(),
        reasons: Vec::new(),
        selected,
        target,
        hidden,
        focus,
        show_hide,
        multi,
        anchors,
        documents,
        other_anchors,
        ids,
        settings,
    };
    let issues = designcraft_doc::button_issues(&doc, target);
    let short = target_short(target);
    let m = v.rows.len();
    for (i, entry) in v.rows.iter().enumerate() {
        let caption = action_caption(app, &v, &entry.action);
        // `button_issues` reports enabled actions; a switched-off one still shows whether the target carries it.
        let reason = issues
            .iter()
            .find(|x| x.id == id && x.event == event && x.index == i)
            .map(|x| x.reason)
            .or_else(|| (!entry.enabled && (!event.supported(target) || !entry.action.supported(target))).then_some(IssueReason::Unsupported));
        let (marker, suffix) = match reason {
            Some(IssueReason::Unsupported) => (
                Some(tr(app, "(not in {format})").replace("{format}", short)),
                format!(", {}", tr(app, "not in {format}").replace("{format}", short)),
            ),
            Some(IssueReason::Broken) => (Some(tr(app, "(missing target)")), format!(", {}", tr(app, "missing target"))),
            None => (None, String::new()),
        };
        let place = tr(app, "{n} of {m}").replace("{n}", &(i + 1).to_string()).replace("{m}", &m.to_string());
        let state = tr(app, if entry.enabled { "on" } else { "off" });
        v.names.push(format!("{caption}, {place}, {state}{suffix}"));
        v.captions.push(caption);
        v.markers.push(marker);
        v.reasons.push(reason);
    }
    Some((v, keyed))
}

/// The formats the selected action works in, or why it doesn't run.
fn support_note(app: &DesignApp, v: &ActionsView, i: usize) -> Option<String> {
    let entry = v.rows.get(i)?;
    if v.reasons.get(i).copied().flatten() == Some(IssueReason::Broken) {
        return Some(tr(app, "Its target is missing, so it is skipped."));
    }
    let formats: Vec<String> = TARGETS.iter().filter(|t| v.event.supported(t.0) && entry.action.supported(t.0)).map(|t| tr(app, t.1)).collect();
    Some(if formats.is_empty() {
        tr(app, "Not carried by any export format.")
    } else {
        tr(app, "Works in: {formats}").replace("{formats}", &formats.join(", "))
    })
}

/// The Buttons section: the Event menu, the action list with its buttons, the selected action's settings, Hidden
/// Until Triggered and the export target the markers check. It returns what it asks for.
fn draw_actions(app: &DesignApp, ui: &mut Ui, v: &ActionsView, text: Option<&mut InteractiveDraft<String>>) -> Vec<ActionEdit> {
    let editable = InteractiveFields::editable(ui);
    let mut edits: Vec<ActionEdit> = Vec::new();
    caption(ui, "button_event_caption", tr(app, "Event:"));
    let events: Vec<String> = ButtonEvent::ALL
        .iter()
        .zip(v.counts)
        .map(|(e, n)| if n > 0 { format!("{} ({n})", tr(app, e.label())) } else { tr(app, e.label()) })
        .collect();
    let current = ButtonEvent::ALL.iter().position(|e| *e == v.event).unwrap_or(0);
    if let Some(i) = select_at(ui, v.ids.event, &tr(app, "Event"), current, &events, None) {
        edits.push(ActionEdit::Event(ButtonEvent::ALL[i]));
    }

    caption(ui, "button_actions_caption", tr(app, "Actions:"));
    draw_action_list(app, ui, v, editable, &mut edits);

    let selected = v.selected.filter(|i| *i < v.rows.len());
    draw_action_buttons(app, ui, v, editable, selected, &mut edits);

    if let Some(i) = selected {
        draw_action_settings(app, ui, v, editable, i, text, &mut edits);
    }

    if let Some(hidden) = v.hidden {
        let mut on = hidden;
        if check_at(ui, v.ids.hidden, &tr(app, "Hidden Until Triggered"), &mut on, true) {
            edits.push(ActionEdit::Hidden(on));
        }
    }
    caption(ui, "button_target_caption", tr(app, "Check actions for:"));
    let options: Vec<String> = TARGETS.iter().map(|t| tr(app, t.1)).collect();
    let current = TARGETS.iter().position(|t| t.0 == v.target).unwrap_or(0);
    if let Some(pick) = select_at(ui, v.ids.target, &tr(app, "Check actions for"), current, &options, None) {
        edits.push(ActionEdit::Target(TARGETS[pick].0));
    }
    edits
}

/// The action rows of the chosen event, with their switches, markers and drag reorder.
fn draw_action_list(app: &DesignApp, ui: &mut Ui, v: &ActionsView, editable: bool, edits: &mut Vec<ActionEdit>) {
    if v.rows.is_empty() {
        hint(ui, "button_actions_empty", tr(app, "No actions. Add one with +."));
    } else {
        let source = ActionRows { enabled: v.rows.iter().map(|e| e.enabled).collect() };
        let mut selection = v.selected.map_or_else(Selection::default, Selection::single);
        let run_name = tr(app, "Run {row}");
        let columns = vec![
            ColumnSpec::toggle(ACTION_ON, Label::Empty, ToggleColumn::default()),
            ColumnSpec::new(ACTION_NAME, Label::Empty, ColumnWidth::fill(1.0)),
        ];
        let mut list = List::<usize>::new(tr(app, "Actions"))
            .id_salt(v.ids.list)
            .select(SelectMode::Single)
            .arrows_select(true)
            .natural_height(true)
            .header(false)
            .columns(columns)
            .reorder(ReorderRule::new())
            .enabled(editable)
            .sizing(Sizing::FillWidth)
            .selection(Bind::bound(&mut selection));
        if let Some(PendingFocus::Row(i)) = v.focus {
            list = list.keyboard_lead(Bind::given(Some(i)));
        }
        let out = list.show_items(ui, &source, &mut |key, icx| {
            let i = *key;
            let on = v.rows.get(i).is_some_and(|e| e.enabled);
            let mut row = ListRow::new(v.captions.get(i).cloned().unwrap_or_default())
                .accessible_name(v.names.get(i).cloned().unwrap_or_default())
                .toggle(ToggleCell::check(ACTION_ON, ToggleState::of(on), run_name.clone()))
                .cells(icx.cells())
                .state(icx.row.clone());
            if let Some(Some(marker)) = v.markers.get(i) {
                row = row.trailing(marker.clone());
            }
            row
        });
        for event in out.events {
            match event {
                CollectionEvent::Toggle(edit) => {
                    if let Some(cell) = settled(edit)
                        && cell.column == ACTION_ON
                    {
                        edits.push(ActionEdit::Toggle(cell.key, cell.on));
                    }
                }
                CollectionEvent::Reorder(edit) => {
                    if let Some(mv) = settled(edit)
                        && mv.key != mv.to
                    {
                        edits.push(ActionEdit::Move(mv.key, mv.to));
                    }
                }
                _ => {}
            }
        }
        let now = selection.items.first().copied();
        if editable && now != v.selected {
            edits.push(ActionEdit::Select(now));
        }
        if editable {
            if matches!(v.focus, Some(PendingFocus::Row(_))) {
                let _ = craft_ui_widgets::runtime::focus::request(ui.ctx(), craft_ui_widgets::runtime::focus::FocusTarget::Id(out.response.id));
            }
            // `has_focus` reads the context, so it can't run inside `data_mut`.
            let state = (out.response.id, out.response.has_focus());
            ui.data_mut(|d| d.insert_temp(v.ids.list_state, state));
        }
    }
}

/// "+", "−", Move Up and Move Down, acting on the selected row.
fn draw_action_buttons(app: &DesignApp, ui: &mut Ui, v: &ActionsView, editable: bool, selected: Option<usize>, edits: &mut Vec<ActionEdit>) {
    let kinds = action_kinds();
    let short = target_short(v.target);
    Row::new().id_salt("button_action_buttons").fill_width().show(ui, |ui, _| {
        let add = Button::new(tr(app, "Add Action"))
            .painted("+".to_owned())
            .id(v.ids.add)
            .enabled(editable)
            .size(ControlSize::Sm)
            .popup(PopupKind::Menu)
            .show(ui);
        if editable && v.focus == Some(PendingFocus::Add) {
            let _ = craft_ui_widgets::runtime::focus::request(ui.ctx(), craft_ui_widgets::runtime::focus::FocusTarget::Id(add.response.id));
        }
        let _ = Menu::new(tr(app, "Add Action")).id_salt("button_add_menu").opened_by(&add.response, Trigger::Click).show(ui, |ui, _| {
            for (kind, sample) in &kinds {
                let mut label = tr(app, sample.label());
                if !sample.supported(v.target) {
                    label = format!("{label} {}", tr(app, "(not in {format})").replace("{format}", short));
                }
                if MenuItem::new(label).id_salt(*kind).enabled(editable).show(ui).ran && editable {
                    edits.push(if *kind == "openFile" { ActionEdit::ChooseFile(None) } else { ActionEdit::Add(kind) });
                }
            }
        });
        if action_button_at(ui, v.ids.remove, &tr(app, "Delete Selected Action"), Some("−"), selected.is_some())
            && let Some(i) = selected
        {
            edits.push(ActionEdit::Remove(i));
        }
        if action_button_at(ui, v.ids.up, &tr(app, "Move Up"), None, selected.is_some_and(|i| i > 0))
            && let Some(i) = selected
        {
            edits.push(ActionEdit::Move(i, i - 1));
        }
        if action_button_at(ui, v.ids.down, &tr(app, "Move Down"), None, selected.is_some_and(|i| i + 1 < v.rows.len()))
            && let Some(i) = selected
        {
            edits.push(ActionEdit::Move(i, i + 1));
        }
    });
}

/// The settings of the selected action, row `i`.
fn draw_action_settings(
    app: &DesignApp,
    ui: &mut Ui,
    v: &ActionsView,
    editable: bool,
    i: usize,
    mut text: Option<&mut InteractiveDraft<String>>,
    edits: &mut Vec<ActionEdit>,
) {
    use ButtonAction as B;
    let Some(entry) = v.rows.get(i) else { return };
    if let Some(note) = support_note(app, v, i) {
        hint(ui, "button_action_support", note);
    }
    let s = &v.settings;
    let zoom_row = |ui: &mut Ui, zoom: Zoom| -> Option<Zoom> {
        let options: Vec<String> = ZOOMS.iter().map(|(_, l)| tr(app, l)).collect();
        let current = ZOOMS.iter().position(|(z, _)| *z == zoom).unwrap_or(0);
        select_at(ui, s.id("zoom"), &tr(app, "Zoom"), current, &options, None).map(|i| ZOOMS[i].0)
    };
    match &entry.action {
        B::GoToPage { page, zoom } => {
            let total = v.doc.page_count().max(1);
            Row::new().id_salt("button_page").fill_width().show(ui, |ui, _| {
                Text::new(tr(app, "Page")).id_salt("button_page_caption").show(ui);
                let out = NumberField::new(tr(app, "Button target page"), Bind::given(Some((page + 1) as f64)))
                    .id(s.id("page"))
                    .enabled(editable)
                    .range(1.0..=(total as f64))
                    .step(1.0)
                    .snap_typed(true)
                    .fixed_decimals(0)
                    .commit_decimals(0)
                    .sizing(Sizing::FillWidth)
                    .show(ui);
                if editable
                    && let Some(Some(n)) = out.edit.events.committed().copied()
                    && n.is_finite()
                {
                    let shown = (n.round().max(1.0) as usize).min(total);
                    if shown != page + 1 {
                        edits.push(ActionEdit::Change(i, B::GoToPage { page: shown - 1, zoom: *zoom }));
                    }
                }
            });
            if let Some(zoom) = zoom_row(ui, *zoom) {
                edits.push(ActionEdit::Change(i, B::GoToPage { page: *page, zoom }));
            }
        }
        B::GoToFirstPage { zoom } | B::GoToLastPage { zoom } | B::GoToNextPage { zoom } | B::GoToPreviousPage { zoom } => {
            if let Some(zoom) = zoom_row(ui, *zoom) {
                let action = match &entry.action {
                    B::GoToFirstPage { .. } => B::GoToFirstPage { zoom },
                    B::GoToLastPage { .. } => B::GoToLastPage { zoom },
                    B::GoToNextPage { .. } => B::GoToNextPage { zoom },
                    _ => B::GoToPreviousPage { zoom },
                };
                edits.push(ActionEdit::Change(i, action));
            }
        }
        B::GoToUrl { url } => {
            if let Some(draft) = text.as_deref_mut()
                && text_field(ui, s, "url", &tr(app, "Button URL"), &mut draft.value)
                && draft.value != *url
            {
                edits.push(ActionEdit::Change(i, B::GoToUrl { url: draft.value.clone() }));
            }
        }
        B::GoToDestination { anchor, document, anchor_name, zoom } => {
            let mut docs: Vec<Option<String>> = vec![None];
            docs.extend(v.documents.iter().cloned().map(Some));
            if !document.is_empty() && !docs.iter().any(|d| d.as_deref() == Some(document.as_str())) {
                docs.push(Some(document.clone()));
            }
            let mut labels: Vec<String> = docs.iter().map(|d| d.as_deref().map_or_else(|| tr(app, "This Document"), file_name)).collect();
            labels.push(tr(app, "Choose…"));
            let current = docs.iter().position(|d| d.as_deref().unwrap_or("") == document.as_str()).unwrap_or(0);
            caption(ui, "button_destination_document", tr(app, "Document:"));
            if let Some(pick) = select_at(ui, s.id("document"), &tr(app, "Destination document"), current, &labels, None) {
                match docs.get(pick) {
                    Some(None) => {
                        let (first, _) = v.anchors.first().cloned().unwrap_or_default();
                        edits.push(ActionEdit::Change(
                            i,
                            B::GoToDestination { anchor: first, document: String::new(), anchor_name: String::new(), zoom: *zoom },
                        ));
                    }
                    Some(Some(path)) => edits.push(ActionEdit::Document(i, Some(path.clone()), *zoom)),
                    None => edits.push(ActionEdit::Document(i, None, *zoom)),
                }
            }
            let this = document.is_empty();
            let anchors = if this { &v.anchors } else { &v.other_anchors };
            caption(ui, "button_destination_anchor", tr(app, "Anchor:"));
            if anchors.is_empty() {
                let entries = [Entry::new(0usize, tr(app, "No text anchors")).enabled(false)];
                let _ = Select::new(tr(app, "Anchor"), Bind::given(0usize), &entries)
                    .id(s.id("anchor"))
                    .enabled(false)
                    .sizing(Sizing::FillWidth)
                    .show(ui);
            } else {
                let names: Vec<String> = anchors.iter().map(|(_, n)| n.clone()).collect();
                let current = anchors.iter().position(|(id, n)| if this { id == anchor } else { n == anchor_name }).unwrap_or(usize::MAX);
                let missing = (current == usize::MAX).then(|| tr(app, "(missing target)"));
                if let Some(pick) = select_at(ui, s.id("anchor"), &tr(app, "Anchor"), current, &names, missing)
                    && let Some((id, name)) = anchors.get(pick)
                {
                    let action = if this {
                        B::GoToDestination { anchor: *id, document: String::new(), anchor_name: String::new(), zoom: *zoom }
                    } else {
                        B::GoToDestination { anchor: 0, document: document.clone(), anchor_name: name.clone(), zoom: *zoom }
                    };
                    edits.push(ActionEdit::Change(i, action));
                }
            }
            if let Some(zoom) = zoom_row(ui, *zoom) {
                edits.push(ActionEdit::Change(
                    i,
                    B::GoToDestination { anchor: *anchor, document: document.clone(), anchor_name: anchor_name.clone(), zoom },
                ));
            }
        }
        B::ShowHide { targets } => {
            if v.show_hide.is_empty() {
                hint(ui, "button_showhide_empty", tr(app, "No other buttons or form fields."));
            }
            let words = [tr(app, "Show"), tr(app, "Hide"), tr(app, "No change")];
            for (tid, label) in &v.show_hide {
                let current = targets.iter().find(|t| t.id == *tid).map_or(2usize, |t| if t.show { 0 } else { 1 });
                Text::new(label.clone()).id_salt(("button_showhide_name", tid.0)).show(ui);
                let group = s.id("showhide").with(tid.0);
                let name = tr(app, "{name} visibility").replace("{name}", label);
                let out = RadioGroup::new(name, Bind::given(current)).id(group).enabled(editable).show(ui, |ui, _| {
                    Row::new().id_salt(("button_showhide_row", tid.0)).show(ui, |ui, _| {
                        for (value, word) in words.iter().enumerate() {
                            Radio::new(value).id(group.with(value)).label(word.clone()).show(ui);
                        }
                    });
                });
                if let Some(pick) = out.output.events.committed().copied().filter(|p| editable && *p != current && *p < 3) {
                    // Targets no longer listed (deleted, or no longer a button or field) drop out, which repairs a broken action.
                    let listed = |id: ItemId| v.show_hide.iter().any(|(other, _)| *other == id);
                    let mut next: Vec<VisibilityTarget> = targets.iter().filter(|t| t.id != *tid && listed(t.id)).copied().collect();
                    if pick < 2 {
                        next.push(VisibilityTarget { id: *tid, show: pick == 0 });
                    }
                    edits.push(ActionEdit::Change(i, B::ShowHide { targets: next }));
                }
            }
        }
        B::GoToState { object, state } => {
            let at = v.multi.iter().position(|m| m.0 == *object);
            if let Some(o) = object_row(app, ui, v, at) {
                edits.push(ActionEdit::Change(i, B::GoToState { object: v.multi[o].0, state: 0 }));
            }
            let states: Vec<String> = at.map(|o| v.multi[o].2.clone()).unwrap_or_default();
            let current = if *state < states.len() { *state } else { usize::MAX };
            let missing = (current == usize::MAX).then(|| tr(app, "(missing target)"));
            if let Some(pick) = select_at(ui, s.id("state"), &tr(app, "State"), current, &states, missing) {
                edits.push(ActionEdit::Change(i, B::GoToState { object: *object, state: pick }));
            }
        }
        B::GoToNextState { object, wrap } | B::GoToPreviousState { object, wrap } => {
            let next = matches!(entry.action, B::GoToNextState { .. });
            let make = |object: ItemId, wrap: bool| if next { B::GoToNextState { object, wrap } } else { B::GoToPreviousState { object, wrap } };
            let at = v.multi.iter().position(|m| m.0 == *object);
            if let Some(o) = object_row(app, ui, v, at) {
                edits.push(ActionEdit::Change(i, make(v.multi[o].0, *wrap)));
            }
            let mut looped = *wrap;
            if check_at(ui, s.id("loop"), &tr(app, "Loop"), &mut looped, true) {
                edits.push(ActionEdit::Change(i, make(*object, looped)));
            }
        }
        B::GoToPreviousView | B::GoToNextView => {}
        B::OpenFile { path } => {
            if let Some(draft) = text
                && text_field(ui, s, "path", &tr(app, "File to open"), &mut draft.value)
                && draft.value != *path
            {
                edits.push(ActionEdit::Change(i, B::OpenFile { path: draft.value.clone() }));
            }
            if action_button_at(ui, s.id("choose"), &tr(app, "Choose…"), None, true) {
                edits.push(ActionEdit::ChooseFile(Some(i)));
            }
        }
        B::ViewZoom { view } => {
            let options: Vec<String> = VIEWS.iter().map(|(_, l)| tr(app, l)).collect();
            let current = VIEWS.iter().position(|(z, _)| z == view).unwrap_or(0);
            if let Some(pick) = select_at(ui, s.id("view"), &tr(app, "View Zoom"), current, &options, None) {
                edits.push(ActionEdit::Change(i, B::ViewZoom { view: VIEWS[pick].0 }));
            }
        }
    }
}

/// The Object menu of a state action: the multi-state object picked this pass, by its index in `v.multi`.
fn object_row(app: &DesignApp, ui: &mut Ui, v: &ActionsView, at: Option<usize>) -> Option<usize> {
    let names: Vec<String> = v.multi.iter().map(|m| m.1.clone()).collect();
    let missing = at.is_none().then(|| tr(app, "(missing target)"));
    select_at(ui, v.settings.id("object"), &tr(app, "Object"), at.unwrap_or(usize::MAX), &names, missing)
}

/// A small push button at `id` named `name`, painting `painted` when given; it reports a click only where the panel
/// may edit.
fn action_button_at(ui: &mut Ui, id: egui::Id, name: &str, painted: Option<&str>, enabled: bool) -> bool {
    let enabled = enabled && InteractiveFields::editable(ui);
    let button = Button::new(name.to_owned()).id(id).enabled(enabled).size(ControlSize::Sm);
    let button = match painted {
        Some(text) => button.painted(text.to_owned()),
        None => button,
    };
    button.show(ui).clicked() && enabled
}

/// The params of `button.addAction` for a new action of `kind` on the chosen event: page 1, the first text anchor,
/// the first multi-state object and its first state, a URL to complete.
fn add_params(v: &ActionsView, kind: &str) -> Value {
    let mut p = serde_json::Map::new();
    p.insert("event".into(), json!(v.event.id()));
    p.insert("action".into(), json!(kind));
    match kind {
        "page" => {
            p.insert("page".into(), json!(0));
        }
        "url" => {
            p.insert("url".into(), json!("https://"));
        }
        "destination" => {
            if let Some((anchor, _)) = v.anchors.first() {
                p.insert("anchor".into(), json!(anchor));
            }
        }
        "showHide" => {
            p.insert("targets".into(), json!([]));
        }
        "state" | "nextState" | "previousState" => {
            if let Some((object, ..)) = v.multi.first() {
                p.insert("object".into(), json!(object.0));
                if kind == "state" {
                    p.insert("state".into(), json!(0));
                } else {
                    p.insert("wrap".into(), json!(false));
                }
            }
        }
        "viewZoom" => {
            p.insert("view".into(), json!(ViewZoom::FitPage));
        }
        _ => {}
    }
    Value::Object(p)
}

/// `params` with the buttons a list edit changes: `id` for the shown object alone, else `ids` for it and the
/// selected buttons that hold the same list ([`ActionsView::peers`]).
fn with_buttons(peers: &[ItemId], mut params: serde_json::Map<String, Value>) -> Value {
    let (key, ids) = match peers {
        [one] => ("id", json!(one.0)),
        _ => ("ids", json!(peers.iter().map(|i| i.0).collect::<Vec<_>>())),
    };
    params.insert(key.into(), ids);
    Value::Object(params)
}

/// What an edit deferred until a file chooser closes was made against: the document, as it was
/// (File › Revert keeps the uid and replaces the document), and the shown list of each button.
struct ChooserGuard {
    uid: u64,
    epoch: u64,
    event: ButtonEvent,
    lists: Vec<(ItemId, Vec<ActionEntry>)>,
}

impl ChooserGuard {
    fn new(app: &DesignApp, peers: &[ItemId], event: ButtonEvent) -> Option<Self> {
        let st = app.session.active()?;
        let lists = peers.iter().map(|id| (*id, button_actions(&st.doc, *id, event))).collect();
        Some(ChooserGuard { uid: st.uid, epoch: st.identity_epoch, event, lists })
    }

    /// Whether the answer still applies: the same document, and every list as it was, so the row
    /// index names the action the chooser was opened for.
    fn holds(&self, app: &DesignApp) -> bool {
        app.session.active().is_some_and(|st| {
            st.uid == self.uid
                && st.identity_epoch == self.epoch
                && self.lists.iter().all(|(id, list)| button_actions(&st.doc, *id, self.event) == *list)
        })
    }
}

/// The actions of item `id` (on a spread or anchored in text) for `event`.
fn button_actions(doc: &designcraft_doc::Document, id: ItemId, event: ButtonEvent) -> Vec<ActionEntry> {
    doc.item(id).or_else(|| doc.anchored_item(id)).and_then(|it| it.button.as_ref()).map_or_else(Vec::new, |b| b.actions(event).to_vec())
}

const CHANGED_WHILE_CHOOSING: &str = "The button changed while the file chooser was open. Choose the file again.";

/// `params` with the row it edits: the buttons, the event and the row's index.
fn row_params(v: &ActionsView, index: usize, mut params: serde_json::Map<String, Value>) -> Value {
    params.insert("event".into(), json!(v.event.id()));
    params.insert("index".into(), json!(index));
    with_buttons(&v.peers, params)
}

/// Runs the edits the Buttons section asked for, then sets where focus and the selected row go next.
fn apply_actions(app: &mut DesignApp, ui: &Ui, v: &ActionsView, edits: Vec<ActionEdit>) {
    if !InteractiveFields::editable(ui) {
        return;
    }
    let mut focus: Option<PendingFocus> = None;
    let mut row: Option<Option<usize>> = None;
    let n = v.rows.len();
    for edit in edits {
        match edit {
            ActionEdit::Event(event) => {
                ui.data_mut(|d| d.insert_temp(v.ids.event_state, event));
            }
            ActionEdit::Target(target) => {
                ui.data_mut(|d| d.insert_temp(v.ids.target_state, target));
            }
            ActionEdit::Select(i) => row = Some(i),
            ActionEdit::Add(kind) => match app.run("button.addAction", add_params(v, kind)) {
                Ok(_) => {
                    row = Some(Some(n));
                    focus = Some(PendingFocus::Row(n));
                }
                Err(e) => app.status_error("Buttons", e),
            },
            ActionEdit::Remove(i) => match app.run("button.removeAction", row_params(v, i, serde_json::Map::new())) {
                Ok(_) if i + 1 < n => {
                    row = Some(Some(i));
                    focus = Some(PendingFocus::Row(i));
                }
                Ok(_) => {
                    row = Some(i.checked_sub(1));
                    focus = Some(PendingFocus::Add);
                }
                Err(e) => app.status_error("Buttons", e),
            },
            ActionEdit::Move(from, to) => {
                let mut params = serde_json::Map::new();
                params.insert("event".into(), json!(v.event.id()));
                params.insert("from".into(), json!(from));
                params.insert("to".into(), json!(to));
                match app.run("button.moveAction", with_buttons(&v.peers, params)) {
                    Ok(_) => {
                        let to = to.min(n.saturating_sub(1));
                        row = Some(Some(to));
                        focus = Some(PendingFocus::Row(to));
                    }
                    Err(e) => app.status_error("Buttons", e),
                }
            }
            ActionEdit::Toggle(i, on) => {
                let mut params = serde_json::Map::new();
                params.insert("enabled".into(), json!(on));
                if let Err(e) = app.run("button.editAction", row_params(v, i, params)) {
                    app.status_error("Buttons", e);
                }
            }
            ActionEdit::Change(i, action) => {
                if let Err(e) = app.run("button.editAction", row_params(v, i, action_params(&action))) {
                    app.status_error("Buttons", e);
                }
            }
            ActionEdit::Document(i, path, zoom) => {
                let (peers, event, doc_path) = (v.peers.clone(), v.event.id(), v.doc_path.clone());
                let guard = ChooserGuard::new(app, &v.peers, v.event);
                // The first anchor of the other document is the default; the Anchor menu then lists them all.
                let set = move |app: &mut DesignApp, path: String| {
                    if !guard.as_ref().is_some_and(|g| g.holds(app)) {
                        app.status_error("Buttons", tr(app, CHANGED_WHILE_CHOOSING));
                        return;
                    }
                    let anchors =
                        app.session.execute("anchor.list", &json!({"path": resolve_path(doc_path.as_deref(), &path)})).map(|v| anchor_rows(&v));
                    let name = anchors.ok().and_then(|a| a.into_iter().next()).map(|(_, n)| n).unwrap_or_default();
                    let action = ButtonAction::GoToDestination { anchor: 0, document: path, anchor_name: name, zoom };
                    let mut params = action_params(&action);
                    params.insert("event".into(), json!(event));
                    params.insert("index".into(), json!(i));
                    if let Err(e) = app.run("button.editAction", with_buttons(&peers, params)) {
                        app.status_error("Buttons", e);
                    }
                };
                match path {
                    Some(path) => set(app, path),
                    None => {
                        let asked = app.ask_open("document", crate::app::file_dialogs::Bound::Document, move |app, path| {
                            set(app, path);
                            Ok(Value::Null)
                        });
                        if let Err(e) = asked {
                            app.status_error("Buttons", e);
                        }
                    }
                }
            }
            ActionEdit::ChooseFile(index) => {
                let (peers, event) = (v.peers.clone(), v.event.id());
                let (item, shown_event, row_state, focus_state) = (v.item, v.event, v.ids.row_state, v.ids.focus_state);
                // A new action goes on the objects selected now, not on what is selected when the dialog closes.
                let selection: Vec<u64> = app.session.active().map(|d| d.selection.items.iter().map(|i| i.0).collect()).unwrap_or_default();
                // Adding needs only the same document, for the selected ids; a row edit also needs the list unchanged.
                let guard = ChooserGuard::new(app, if index.is_some() { &v.peers } else { &[] }, v.event);
                let asked = app.ask_open("openFile", crate::app::file_dialogs::Bound::Document, move |app, path| {
                    if !guard.as_ref().is_some_and(|g| g.holds(app)) {
                        app.status_error("Buttons", tr(app, CHANGED_WHILE_CHOOSING));
                        return Ok(Value::Null);
                    }
                    let r = match index {
                        Some(i) => {
                            let mut params = serde_json::Map::new();
                            params.insert("event".into(), json!(event));
                            params.insert("index".into(), json!(i));
                            params.insert("action".into(), json!("openFile"));
                            params.insert("path".into(), json!(path));
                            app.run("button.editAction", with_buttons(&peers, params))
                        }
                        None => {
                            let r = app.run("button.addAction", json!({"ids": selection, "event": event, "action": "openFile", "path": path}));
                            // The new action, last in the list, is selected and takes focus, as after "+".
                            let count = app
                                .session
                                .active()
                                .and_then(|d| d.doc.item(item))
                                .and_then(|it| it.button.as_ref())
                                .map_or(0, |b| b.actions(shown_event).len());
                            if r.is_ok()
                                && let (Some(ctx), Some(last)) = (app.egui_ctx.clone(), count.checked_sub(1))
                            {
                                ctx.data_mut(|d| {
                                    d.insert_temp(row_state, last);
                                    d.insert_temp(focus_state, PendingFocus::Row(last));
                                });
                            }
                            r
                        }
                    };
                    if let Err(e) = r {
                        app.status_error("Buttons", e);
                    }
                    Ok(Value::Null)
                });
                if let Err(e) = asked {
                    app.status_error("Buttons", e);
                }
            }
            ActionEdit::Hidden(hidden) => {
                if let Err(e) = app.run("button.hiddenUntilTriggered", json!({"hidden": hidden})) {
                    app.status_error("Buttons", e);
                }
            }
        }
    }
    let row_state = v.ids.row_state;
    ui.data_mut(|d| {
        match row {
            Some(Some(i)) => {
                d.insert_temp(row_state, i);
            }
            Some(None) => {
                d.remove::<usize>(row_state);
            }
            None => {}
        }
        match focus {
            Some(f) => {
                d.insert_temp(v.ids.focus_state, f);
            }
            None => {
                d.remove::<PendingFocus>(v.ids.focus_state);
            }
        }
    });
    // What this pass ended with, so the next pass can tell a change made elsewhere.
    let count = app.session.active().and_then(|d| d.doc.item(v.item)).and_then(|it| it.button.as_ref()).map_or(0, |b| b.actions(v.event).len());
    let uid = app.session.active().map_or(v.uid, |d| d.uid);
    ui.data_mut(|d| d.insert_temp(v.ids.seen_state, (uid, v.item.0, v.event, count)));
}

/// Buttons and Forms: the selected object's events and their actions, then its form field. The drafts of the text
/// settings and of the form field belong to the document, the selected objects and the action or kind they were typed
/// under.
pub(super) fn buttons(app: &mut DesignApp, ui: &mut Ui) {
    use designcraft_doc::FieldKind as K;

    let text_key = ui.make_persistent_id("interactive-button-text-draft");
    let form_key = ui.make_persistent_id("interactive-form-draft");
    let Some(id) = app.session.active().and_then(|d| d.selection.items.first().copied()) else {
        if InteractiveFields::editable(ui) {
            ui.data_mut(|data| {
                data.remove::<InteractiveDraft<String>>(text_key);
                data.remove::<InteractiveDraft<(String, String, String)>>(form_key);
            });
        }
        let empty = tr(app, "Select an object to make it a button.");
        Stack::new().id_salt("interactive_buttons_empty").fill_width().show(ui, |ui, _| hint(ui, "buttons_empty", empty.clone()));
        return;
    };
    let Some((view, keyed)) = actions_view(app, ui, id) else { return };
    let text_source = view.selected.and_then(|i| view.rows.get(i)).and_then(|e| match &e.action {
        designcraft_doc::ButtonAction::GoToUrl { url } => Some(url.clone()),
        designcraft_doc::ButtonAction::OpenFile { path } => Some(path.clone()),
        _ => None,
    });
    let mut text_draft = text_source.map(|source| InteractiveDraft::read(ui, text_key, view.settings.identity, source));
    let ff = app.session.active().and_then(|d| d.doc.item(id)).and_then(|it| it.form_field.clone());
    let kinds = [
        (None, "Not a form field"),
        (Some(K::TextField), "Text Field"),
        (Some(K::CheckBox), "Check Box"),
        (Some(K::ComboBox), "Combo Box"),
        (Some(K::ListBox), "List Box"),
        (Some(K::Signature), "Signature Field"),
    ];
    let form_kind = ff.as_ref().map(|f| f.kind);
    let form_controls = InteractiveFields::new(app, ui, ("form", form_kind.map(|kind| kind as u8)));
    let form_options: Vec<_> = kinds.iter().map(|(_, label)| tr(app, label)).collect();
    let mut form_draft =
        ff.as_ref().map(|f| InteractiveDraft::read(ui, form_key, form_controls.identity, (f.name.clone(), f.value.clone(), f.options.join(", "))));

    let (mut action_edits, mut kind_pick) = (Vec::<ActionEdit>::new(), None);
    let (mut form_sets, mut commit) = (Vec::<Value>::new(), false);
    Stack::new().id_salt("interactive_buttons").fill_width().show(ui, |ui, _| {
        action_edits = draw_actions(app, ui, &view, text_draft.as_mut());
        Divider::horizontal().show(ui);
        caption(ui, "form_field", tr(app, "Form Field"));
        kind_pick =
            choice(ui, &form_controls, "kind", &tr(app, "Form Field Type"), kinds.iter().position(|k| k.0 == form_kind).unwrap_or(0), &form_options);
        if kind_pick.is_some() {
            // The old fields may lose focus while the kind is picked. Their pending transaction belongs to the old kind.
            return;
        }
        let (Some(f), Some(draft)) = (&ff, form_draft.as_mut()) else { return };
        let (name, value, opts) = &mut draft.value;
        caption(ui, "form_name", tr(app, "Name"));
        commit |= text_field(ui, &form_controls, "name", &tr(app, "Form field name"), name);
        if f.kind == K::CheckBox {
            let mut on = !f.value.is_empty() && f.value != "Off";
            if check_at(ui, form_controls.id("checked"), &tr(app, "Checked by default"), &mut on, true) {
                form_sets.push(json!({"kind": f.kind, "value": if on { "On" } else { "" }}));
            }
        } else if f.kind != K::Signature {
            caption(ui, "form_default", tr(app, "Default"));
            commit |= text_field(ui, &form_controls, "default", &tr(app, "Form field default value"), value);
        }
        if matches!(f.kind, K::ComboBox | K::ListBox) {
            caption(ui, "form_choices", tr(app, "Choices"));
            commit |= text_field(ui, &form_controls, "choices", &tr(app, "Form field choices (separated by commas)"), opts);
        }
        let mut required = f.required;
        if check_at(ui, form_controls.id("required"), &tr(app, "Required"), &mut required, true) {
            form_sets.push(json!({"kind": f.kind, "required": required}));
        }
        if f.kind == K::TextField {
            let mut multiline = f.multiline;
            if check_at(ui, form_controls.id("multiline"), &tr(app, "Multiline"), &mut multiline, true) {
                form_sets.push(json!({"kind": f.kind, "multiline": multiline}));
            }
        }
    });

    let editable = InteractiveFields::editable(ui);
    if editable {
        ui.data_mut(|data| match text_draft {
            Some(draft) => {
                data.insert_temp(text_key, draft);
            }
            None => {
                data.remove::<InteractiveDraft<String>>(text_key);
            }
        });
    }
    action_edits.extend(keyed);
    apply_actions(app, ui, &view, action_edits);
    if let Some(i) = kind_pick
        && let Some((k, _)) = kinds.get(i)
    {
        let _ = match k {
            Some(k) => app.run("form.set", json!({"kind": k})),
            None => app.run("form.clear", json!({})),
        };
        ui.data_mut(|data| data.remove::<InteractiveDraft<(String, String, String)>>(form_key));
        return;
    }
    let (Some(f), Some(draft)) = (ff, form_draft) else {
        if editable {
            ui.data_mut(|data| data.remove::<InteractiveDraft<(String, String, String)>>(form_key));
        }
        return;
    };
    for params in form_sets {
        let _ = app.run("form.set", params);
    }
    if commit {
        let (name, value, opts) = &draft.value;
        let options: Vec<String> = opts.split(',').map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect();
        let _ = app.run("form.set", json!({"kind": f.kind, "name": name, "value": value, "options": options}));
        ui.data_mut(|data| data.remove::<InteractiveDraft<(String, String, String)>>(form_key));
    } else if editable {
        ui.data_mut(|data| data.insert_temp(form_key, draft));
    }
}

/// The Liquid Page Rule menu: the rule committed this pass when it differs from the page's own.
fn rule_select(ui: &mut Ui, id: egui::Id, rule: designcraft_doc::LiquidRule, lang: &str) -> Option<designcraft_doc::LiquidRule> {
    let enabled = InteractiveFields::editable(ui);
    let current = LIQUID_RULES.iter().position(|(r, _)| *r == rule).unwrap_or(usize::MAX);
    let entries: Vec<_> = LIQUID_RULES.iter().enumerate().map(|(i, (_, text))| Entry::new(i, crate::i18n::tr(lang, text).to_string())).collect();
    let out = Select::new(crate::i18n::tr(lang, "Liquid Page Rule").to_string(), Bind::given(current), &entries)
        .id(id)
        .enabled(enabled)
        .placeholder(crate::i18n::tr(lang, liquid_rule_label(rule)).to_string())
        .show(ui);
    // Proposed entries are not page edits; Escape must leave the real rule and Undo alone.
    out.events.committed().and_then(|i| LIQUID_RULES.get(*i)).map(|(r, _)| *r).filter(|r| enabled && *r != rule)
}

/// Liquid Layout: the page's Liquid Page Rule, Content › Auto-Fit and Object Constraints for the selected object
/// on an object-based page, then the page's liquid guides.
pub(super) fn liquid(app: &mut DesignApp, ui: &mut Ui) {
    use designcraft_doc::{Content, Fitting, ObjectLiquid};

    let lang = app.ui.language.clone();
    let t = |text: &str| crate::i18n::tr(&lang, text).to_string();
    // The Page tool's page, the page in view, or (before the canvas lays out) the first.
    let Some(page) = app.session.active().map(|s| s.selection.page.or_else(|| crate::canvas::current_page(app)).unwrap_or(0)) else {
        // The notice alone, with no container: there is nothing else to show or act on.
        hint(ui, "liquid_empty", t("No document."));
        return;
    };
    let Some(d) = app.session.active().map(|d| d.doc.clone()) else { return };
    let Some((si, pi)) = d.page_loc(page) else { return };
    let pg = d.spreads[si].pages[pi].clone();
    let document = app.session.active().map(|st| (st.uid, st.identity_epoch));
    let targets = app.session.active().map(|st| st.selection.items.iter().map(|id| id.0).collect::<Vec<_>>());
    let inherited = d.parent_page_for(page).and_then(|(si, pi)| d.parents.get(si)?.pages.get(pi).map(|pg| (pg.id.0, pg.liquid as u8)));
    // Page IDs survive reordering; indices still bind the exact existing command payload.
    let identity = ui.make_persistent_id(("liquid-workflow", document, (page, si, pi, pg.id.0), targets, pg.liquid as u8, inherited));
    // The selected object (one on this page).
    let item = app
        .session
        .active()
        .and_then(|s| s.selection.items.first().copied())
        .and_then(|id| d.item(id))
        .filter(|it| d.page_of_item(it.id) == Some(page));
    let graphic = item.and_then(|it| if let Content::Graphic(g) = &it.content { Some(g.auto_fit) } else { None });
    let mut auto = graphic.is_some_and(|f| f != Fitting::None);
    let on = item.is_some() && object_based(&d, page);
    let l = item
        .filter(|_| on)
        .map(|it| it.liquid.unwrap_or(ObjectLiquid { resize_width: true, resize_height: true, ..Default::default() }))
        .unwrap_or_default();
    let groups: [(&str, Vec<(&str, &str, bool)>); 2] = [
        ("Resize with Page:", vec![("Height", "resizeHeight", l.resize_height), ("Width", "resizeWidth", l.resize_width)]),
        (
            "Pin:",
            vec![
                ("Top", "pinTop", l.pin_top),
                ("Left", "pinLeft", l.pin_left),
                ("Bottom", "pinBottom", l.pin_bottom),
                ("Right", "pinRight", l.pin_right),
            ],
        ),
    ];
    // Guides have no persistent ID. Bind to the complete structural row sequence,
    // raw coordinates and page identity, not a rounded caption or a shifted index.
    let rows: Vec<_> = pg.guides.iter().map(|g| (g.orientation as u8, g.position.to_bits(), g.spread, g.locked, g.layer.map(|id| id.0))).collect();
    let guide_identity = identity.with(("guides", rows));

    let mut rule_pick = None;
    let mut commands: Vec<(&'static str, Value)> = Vec::new();
    Stack::new().id_salt(("interactive_liquid", document)).fill_width().show(ui, |ui, _| {
        Row::new().id_salt("liquid_rule_header").fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
            caption(ui, "liquid_rule_caption", t("Liquid Page Rule:"));
            caption(ui, "liquid_rule_page", format!("{} {}", t("Page:"), d.page_name(page)));
        });
        rule_pick = rule_select(ui, identity.with("rule"), pg.liquid, &lang);
        Divider::horizontal().show(ui);
        caption(ui, "liquid_content_caption", t("Content:"));
        Stack::new().id_salt("liquid_content").fill_width().indent(2).show(ui, |ui, _| {
            if check_at(ui, identity.with("auto-fit"), &t("Auto-Fit"), &mut auto, graphic.is_some()) {
                commands.push(("object.fittingOptions", json!({"autoFit": auto})));
            }
        });
        caption(ui, "liquid_constraints_caption", t("Object Constraints:"));
        Stack::new().id_salt("liquid_constraints").fill_width().indent(2).show(ui, |ui, _| {
            for (title, boxes) in &groups {
                let title: &str = title;
                caption(ui, ("liquid_group", title), t(title));
                Grid::new(&CONSTRAINT_COLUMNS).id_salt(("liquid_grid", title)).fit(GridFit::Fixed).show(ui, |ui, _| {
                    for &(label, key, value) in boxes {
                        let mut v = value;
                        if check_at(ui, identity.with(("constraint", key)), &t(label), &mut v, on) {
                            commands.push(("liquid.object", json!({key: v})));
                        }
                    }
                });
            }
        });
        if pg.guides.is_empty() {
            return;
        }
        Divider::horizontal().show(ui);
        hint(ui, "liquid_guides", t("Liquid guides"));
        for (gi, g) in pg.guides.iter().enumerate() {
            let mut on = g.liquid;
            let label = format!("{} {}: {:?} at {} ({} {})", t("Liquid guide"), gi + 1, g.orientation, g.position, t("Page"), d.page_name(page));
            if check_at(ui, guide_identity.with(gi), &label, &mut on, true) {
                commands.push(("guide.liquid", json!({"spread": si, "page": pi, "index": gi, "on": on})));
            }
        }
    });
    if let Some(rule) = rule_pick {
        let _ = app.run("liquid.pageRule", json!({"rule": rule, "pages": [page + 1]}));
    }
    for (command, params) in commands {
        let _ = app.run(command, params);
    }
}

/// Media: the selected video or sound's playback options and poster.
pub(super) fn media(app: &mut DesignApp, ui: &mut Ui) {
    let Ok(m) = app.session.execute("media.get", &json!({})) else {
        let empty = tr(app, "Select a placed video or sound (File › Place a .mp4, .mov, .mp3, .wav …).");
        Stack::new().id_salt("interactive_media_empty").fill_width().show(ui, |ui, _| hint(ui, "media_empty", empty.clone()));
        return;
    };
    let identity = app.session.active().map(|st| (st.uid, st.identity_epoch));
    let title = format!("{} — {}", m["kind"].as_str().unwrap_or(""), m["name"].as_str().unwrap_or(""));
    let options = [("playOnPageLoad", "Play on Page Load"), ("loop", "Loop"), ("controls", "Show Controls")];
    let has_poster = !m["poster"].is_null();
    let editable = InteractiveFields::editable(ui);
    let (mut commands, mut choose, mut clear) = (Vec::<(&str, bool)>::new(), false, false);
    Stack::new().id_salt(("interactive_media", identity)).fill_width().show(ui, |ui, _| {
        Text::new(title.clone()).id_salt("media_title").role(TypeRole::BodyStrong).show(ui);
        for (key, label) in options {
            let on = m[key].as_bool().unwrap_or(false);
            let out = Checkbox::new(Bind::given(on)).id_salt(("media_option", key)).label(tr(app, label)).enabled(editable).show(ui);
            if let Some(next) = out.events.committed().copied().filter(|next| *next != on) {
                commands.push((key, next));
            }
        }
        Row::new().id_salt("media_poster").fill_width().show(ui, |ui, _| {
            Text::new(tr(app, "Poster")).id_salt("media_poster_caption").show(ui);
            choose = Button::new(tr(app, "Choose Image…")).id_salt("media_poster_choose").enabled(editable).show(ui).clicked();
            if has_poster {
                clear = Button::new(tr(app, "None")).id_salt("media_poster_none").size(ControlSize::Sm).enabled(editable).show(ui).clicked();
            }
        });
        hint(ui, "media_note", tr(app, "Plays in EPUB export; print and PDF show the poster."));
    });
    for (key, on) in commands {
        let _ = app.run("media.options", json!({key: on}));
    }
    if choose && editable {
        ask_then_run(app, "place", "Media", |path| ("media.options", json!({"poster": {"path": path}})));
    }
    if clear && editable {
        let _ = app.run("media.options", json!({"poster": null}));
    }
}

/// Page Transitions: the current spread's transition for interactive PDF.
pub(super) fn transitions(app: &mut DesignApp, ui: &mut Ui) {
    use designcraft_doc::TransitionKind as K;

    let Some(page) = crate::canvas::current_page(app) else { return };
    let Some(d) = app.session.active().map(|d| d.doc.clone()) else { return };
    let Some((si, _)) = d.page_loc(page) else { return };
    let cur = d.spreads[si].pages.first().and_then(|p| p.transition);
    let identity = app.session.active().map(|st| (st.uid, st.identity_epoch));
    let mut kind = cur.map(|c| c.kind);
    let mut duration = cur.map_or(1.0, |c| c.duration);
    let mut horizontal = cur.is_some_and(|c| c.horizontal);
    // Entry 0 is "None"; entry n + 1 is `K::ALL[n]`.
    let mut entries = vec![Entry::new(0usize, tr(app, "None"))];
    entries.extend(K::ALL.iter().enumerate().map(|(i, k)| Entry::new(i + 1, tr(app, k.label()))));
    let current = kind.and_then(|k| K::ALL.iter().position(|a| *a == k)).map_or(0, |i| i + 1);
    let editable = InteractiveFields::editable(ui);
    let (mut changed, mut all) = (false, false);
    Stack::new().id_salt(("interactive_transitions", identity)).fill_width().show(ui, |ui, _| {
        Text::new(format!("{} {}", tr(app, "Spread"), si + 1)).id_salt("transition_spread").role(TypeRole::BodyStrong).show(ui);
        let out = Select::new(tr(app, "Transition"), Bind::given(current), &entries)
            .id_salt("transition_kind")
            .enabled(editable)
            .sizing(Sizing::Content)
            .show(ui);
        if let Some(&picked) = out.events.committed().filter(|picked| **picked != current) {
            kind = picked.checked_sub(1).and_then(|i| K::ALL.get(i)).copied();
            changed = editable;
        }
        if kind.is_some() {
            Row::new().id_salt("transition_speed").fill_width().show(ui, |ui, _| {
                Text::new(tr(app, "Speed")).id_salt("transition_speed_caption").show(ui);
                let out = NumberField::new(tr(app, "Speed"), Bind::given(Some(duration)))
                    .id_salt("transition_speed_field")
                    .enabled(editable)
                    .range(0.1..=10.0)
                    .step(0.1)
                    .unit(" s")
                    .sizing(Sizing::FillWidth)
                    .show(ui);
                if let Some(Some(next)) = out.edit.events.committed().copied().filter(|_| editable)
                    && next.is_finite()
                    && next != duration
                {
                    duration = next;
                    changed = true;
                }
            });
            if matches!(kind, Some(K::Blinds | K::Box | K::Split)) {
                let label = tr(app, if kind == Some(K::Box) { "Inward" } else { "Horizontal" });
                let out = Checkbox::new(Bind::given(horizontal)).id_salt("transition_horizontal").label(label).enabled(editable).show(ui);
                if let Some(&next) = out.events.committed().filter(|next| **next != horizontal) {
                    horizontal = next;
                    changed |= editable;
                }
            }
        }
        all = Button::new(tr(app, "Apply to All Spreads")).id_salt("transition_all").enabled(editable).show(ui).clicked();
        hint(ui, "transition_note", tr(app, "Transitions play in interactive PDF (full-screen mode)."));
    });
    let params = |all: bool| {
        let k = kind.map_or(json!("none"), |k| json!(k));
        if all {
            json!({"all": true, "kind": k, "duration": duration, "horizontal": horizontal})
        } else {
            json!({"spread": si, "kind": k, "duration": duration, "horizontal": horizontal})
        }
    };
    if changed {
        let _ = app.run("page.transition", params(false));
    }
    if all && editable {
        let _ = app.run("page.transition", params(true));
    }
}

/// The excerpt of a change in Track Changes: its kind and first forty characters, wrapped, struck through when the
/// change is a deletion as the text shows it. A click, Enter or Space shows the change in the text. Its name is the
/// full row name (`label`); `caption` is what it paints.
#[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
struct ChangeExcerpt {
    #[common]
    common: Common,
    caption: String,
    struck: bool,
    /// The context whose fonts lay out the struck caption.
    fonts: egui::Context,
}

/// The look of a change excerpt: caption-size text in the body colour, and the focus ring.
#[derive(Clone, Debug, PartialEq)]
struct ChangeExcerptStyle {
    focus: FocusLook,
    text: Stateful<StyleColor>,
}

impl ComponentStyle for ChangeExcerptStyle {
    fn focus(&self) -> Option<&FocusLook> {
        Some(&self.focus)
    }

    fn metrics(&self) -> Metrics {
        Metrics::new()
    }
}

/// What a change excerpt reports: its response and whether it was activated this pass.
struct ChangeExcerptOutput {
    response: egui::Response,
    clicked: bool,
}

impl Outcome for ChangeExcerptOutput {
    type Value = NoValue;

    fn response(&self) -> &egui::Response {
        &self.response
    }
}

impl ChangeExcerpt {
    fn new(name: String, caption: String, struck: bool, fonts: egui::Context) -> Self {
        ChangeExcerpt { common: Common::new(), caption, struck, fonts }.label(name)
    }

    fn run(&self) -> TextRun<'_> {
        TextRun::spans(vec![Span::new(self.caption.as_str())]).role(TypeRole::Caption).wrap(Wrap::Wrap)
    }
}

impl Component for ChangeExcerpt {
    const ROLE: Role = Role::BUTTON;
    const PARTS: bool = false;
    const OVERLAYS: bool = false;
    type Style = ChangeExcerptStyle;
    type Output = ChangeExcerptOutput;

    fn style(cx: &StyleCx<'_>, _: ChangeExcerptStyleKey) -> ChangeExcerptStyle {
        let colors = &cx.tokens.color;
        let normal = cx.color(colors.text.normal);
        ChangeExcerptStyle {
            focus: cx.focus_look(),
            text: Stateful::new(normal).off(States::new(normal, normal, normal, cx.color(colors.text.disabled))),
        }
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> egui::Vec2 {
        cx.layout_at(&self.run(), cx.room.unwrap_or(f32::INFINITY)).size()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let color = cx.resolve(&cx.style.text);
        let draw = ui.draw();
        let mut layout = draw.layout(&self.run().color(color), cx.content_rect.width());
        if self.struck {
            // The framework's spans have no strike-through: the caption is laid out again with egui's.
            let mut job = (*layout.galley.job).clone();
            for section in &mut job.sections {
                section.format.strikethrough = egui::Stroke::new(1.0, color.0);
            }
            layout.galley = self.fonts.fonts_mut(|fonts| fonts.layout_job(job));
        }
        let line = Flow::new(cx.content_rect, cx.flow.is_rtl()).take_start(layout.size().x).0;
        draw.galley(egui::Pos2::new(line.left(), cx.content_rect.top()), &layout);
    }

    fn finish(self, cx: Cx<'_, Self>) -> ChangeExcerptOutput {
        ChangeExcerptOutput { response: cx.response.clone(), clicked: cx.activation().is_some() }
    }
}

/// A Track Changes action button: named in full, with its short caption painted.
fn track_action(ui: &mut Ui, id: egui::Id, name: &str, painted: &str, enabled: bool) -> bool {
    Button::new(name.to_owned()).painted(painted.to_owned()).id(id).enabled(enabled).size(ControlSize::Sm).variant(Variant::GHOST).show(ui).clicked()
        && enabled
}

/// Track Changes: tracking on or off, and each change with Accept and Reject.
pub(super) fn track_changes(app: &mut DesignApp, ui: &mut Ui) {
    let Some(on) = app.session.active().map(|d| d.doc.settings.track_changes) else { return };
    let lang = app.ui.language.clone();
    let t = |text: &str| crate::i18n::tr(&lang, text).to_string();
    let identity = track_identity(app);
    let root = ui.make_persistent_id(("track-changes-workflow", identity));
    let editable = InteractiveFields::editable(ui);
    let list = app.session.execute("changes.list", &json!({})).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let current = track_identity(app);
    let collection = Value::Array(list.clone()).to_string();
    // Full collection + document/replacement/revision, never a preview or row index.
    let actions = ui.make_persistent_id(("track-changes-actions", current, collection));
    let ready = editable && current == identity;
    let mut track = on;
    let mut commands: Vec<(&'static str, Value)> = Vec::new();
    Stack::new().id_salt(("interactive_track", identity.map(|(uid, epoch, _)| (uid, epoch)))).fill_width().show(ui, |ui, _| {
        check_at(ui, root.with("track"), &t("Track Changes in All Stories"), &mut track, true);
        Divider::horizontal().show(ui);
        if list.is_empty() {
            hint(ui, "track_empty", t("No changes."));
            return;
        }
        Stack::new().id_salt("track_changes").fill_width().scroll(Scroll::vertical()).room_height(LIST_ROOM).show(ui, |ui, _| {
            for c in &list {
                let (story, start) = (c["story"].clone(), c["start"].clone());
                let kind = c["kind"].as_str().unwrap_or("");
                let text: String = c["text"].as_str().unwrap_or("").chars().take(40).collect();
                let row = actions.with(("change", c.to_string()));
                let shown = format!("{} “{}”", t(if kind == "inserted" { "Added" } else { "Deleted" }), text.replace('\n', "¶"));
                // The excerpt takes the whole row; its two actions stand under it at the end edge.
                let excerpt = ChangeExcerpt::new(track_row_name(&t("Show in the text"), c), shown, kind == "deleted", ui.ctx().clone())
                    .id(row.with("show"))
                    .enabled(ready)
                    .tooltip(t("Show in the text"))
                    .sizing(Sizing::FillWidth)
                    .show(ui);
                if excerpt.clicked && ready {
                    commands.push(("text.select", json!({"story": story, "anchor": start, "focus": c["end"].clone()})));
                }
                Row::new().id_salt(("track_actions", c.to_string())).fill_width().align(RowAlign::End).show(ui, |ui, _| {
                    for (command, label, key) in [("changes.accept", "Accept", "accept"), ("changes.reject", "Reject", "reject")] {
                        if track_action(ui, row.with(key), &track_row_name(&t(label), c), &t(label), ready) {
                            commands.push((command, json!({"story": story, "start": start})));
                        }
                    }
                });
            }
        });
        Divider::horizontal().show(ui);
        Row::new().id_salt("track_bulk").fill_width().show(ui, |ui, _| {
            for (command, label, key) in [("changes.acceptAll", "Accept All", "accept-all"), ("changes.rejectAll", "Reject All", "reject-all")] {
                if track_action(ui, actions.with(key), &t(label), &t(label), ready) {
                    commands.push((command, json!({})));
                }
            }
        });
    });
    if track != on && editable && track_identity(app) == identity {
        let _ = app.run("changes.track", json!({"on": track}));
    }
    for (command, params) in commands {
        if track_identity(app) == current {
            let _ = app.run(command, params);
        }
    }
}
