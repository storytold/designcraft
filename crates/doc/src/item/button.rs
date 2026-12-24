//! Buttons and Forms: the events of a button or form field, each with an ordered list of actions,
//! and which of them each export format can carry.

use std::collections::{HashMap, HashSet};

use super::{Deserialize, Item, ItemId, Serialize};
use crate::{Document, StoryId};

fn yes() -> bool {
    true
}

fn is_true(v: &bool) -> bool {
    *v
}

/// The actions of a button or form field, per event. `Some(Button { events: [] })` is a button
/// with no actions; `Item::button == None` means not a button.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Button {
    /// At most one entry per event, kept in [`ButtonEvent`] order. An entry whose list empties is
    /// removed.
    #[serde(default)]
    pub events: Vec<EventActions>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventActions {
    pub event: ButtonEvent,
    /// Run top to bottom; a disabled or broken action is skipped and the rest still run.
    #[serde(default)]
    pub actions: Vec<ActionEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionEntry {
    pub action: ButtonAction,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

impl ActionEntry {
    pub fn new(action: ButtonAction) -> Self {
        ActionEntry { action, enabled: true }
    }
}

/// What starts a button's actions. Declaration order is the order events are listed and stored in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ButtonEvent {
    ReleaseOrTap,
    Release,
    Tap,
    Click,
    RollOver,
    RollOff,
    Focus,
    Blur,
}

impl ButtonEvent {
    /// Every event, in order.
    pub const ALL: [ButtonEvent; 8] = [
        ButtonEvent::ReleaseOrTap,
        ButtonEvent::Release,
        ButtonEvent::Tap,
        ButtonEvent::Click,
        ButtonEvent::RollOver,
        ButtonEvent::RollOff,
        ButtonEvent::Focus,
        ButtonEvent::Blur,
    ];

    /// The serde id (`releaseOrTap`, …).
    pub fn id(self) -> &'static str {
        match self {
            ButtonEvent::ReleaseOrTap => "releaseOrTap",
            ButtonEvent::Release => "release",
            ButtonEvent::Tap => "tap",
            ButtonEvent::Click => "click",
            ButtonEvent::RollOver => "rollOver",
            ButtonEvent::RollOff => "rollOff",
            ButtonEvent::Focus => "focus",
            ButtonEvent::Blur => "blur",
        }
    }

    /// The event for a serde id.
    pub fn from_id(id: &str) -> Option<ButtonEvent> {
        ButtonEvent::ALL.into_iter().find(|e| e.id() == id)
    }

    /// English label (the translation key).
    pub fn label(self) -> &'static str {
        match self {
            ButtonEvent::ReleaseOrTap => "On Release or Tap",
            ButtonEvent::Release => "On Release",
            ButtonEvent::Tap => "On Tap",
            ButtonEvent::Click => "On Click",
            ButtonEvent::RollOver => "On Roll Over",
            ButtonEvent::RollOff => "On Roll Off",
            ButtonEvent::Focus => "On Focus",
            ButtonEvent::Blur => "On Blur",
        }
    }

    /// Whether `target` carries this event in this build.
    pub fn supported(self, target: ExportTarget) -> bool {
        use ExportTarget::{Pdf, Preview};
        match self {
            ButtonEvent::ReleaseOrTap | ButtonEvent::Release => matches!(target, Pdf | Preview),
            ButtonEvent::Tap => matches!(target, Preview),
            ButtonEvent::Click | ButtonEvent::RollOver | ButtonEvent::RollOff => matches!(target, Pdf | Preview),
            ButtonEvent::Focus | ButtonEvent::Blur => matches!(target, Pdf),
        }
    }
}

/// Where a page jump leaves the viewer's zoom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Zoom {
    /// The viewer keeps its zoom.
    #[default]
    Inherit,
    FitPage,
    FitWidth,
    FitHeight,
    FitVisible,
    ActualSize,
}

impl Zoom {
    pub fn is_inherit(&self) -> bool {
        *self == Zoom::Inherit
    }
}

/// The View Zoom action's setting: a zoom, a page layout or a rotation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ViewZoom {
    ActualSize,
    #[default]
    FitPage,
    FitWidth,
    FitVisible,
    SinglePage,
    SinglePageContinuous,
    TwoUp,
    TwoUpContinuous,
    RotateClockwise,
    RotateCounterclockwise,
}

impl ViewZoom {
    /// A zoom, not a page layout or rotation.
    pub fn is_zoom(self) -> bool {
        matches!(self, ViewZoom::ActualSize | ViewZoom::FitPage | ViewZoom::FitWidth | ViewZoom::FitVisible)
    }
}

/// One object a Show/Hide action shows or hides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisibilityTarget {
    pub id: ItemId,
    pub show: bool,
}

/// One action of a button event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ButtonAction {
    /// 0-based absolute page index.
    GoToPage {
        page: usize,
        #[serde(default, skip_serializing_if = "Zoom::is_inherit")]
        zoom: Zoom,
    },
    GoToFirstPage {
        #[serde(default, skip_serializing_if = "Zoom::is_inherit")]
        zoom: Zoom,
    },
    GoToLastPage {
        #[serde(default, skip_serializing_if = "Zoom::is_inherit")]
        zoom: Zoom,
    },
    GoToNextPage {
        #[serde(default, skip_serializing_if = "Zoom::is_inherit")]
        zoom: Zoom,
    },
    GoToPreviousPage {
        #[serde(default, skip_serializing_if = "Zoom::is_inherit")]
        zoom: Zoom,
    },
    /// An address that fails [`crate::is_safe_link_url`] is kept as the file stored it, and never
    /// opened or exported.
    GoToUrl {
        url: String,
    },
    /// A text anchor ([`crate::TextAnchor::id`]) of this document, or, with `document` set, the
    /// destination `anchor_name` in that file (relative to this document's folder when both share
    /// a root, else absolute); `anchor` is not resolved then.
    GoToDestination {
        #[serde(default)]
        anchor: u64,
        #[serde(default)]
        document: String,
        #[serde(default, rename = "anchorName")]
        anchor_name: String,
        #[serde(default, skip_serializing_if = "Zoom::is_inherit")]
        zoom: Zoom,
    },
    ShowHide {
        #[serde(default)]
        targets: Vec<VisibilityTarget>,
    },
    GoToState {
        #[serde(default)]
        object: ItemId,
        #[serde(default)]
        state: usize,
    },
    GoToNextState {
        #[serde(default)]
        object: ItemId,
        /// "Loop": go round from the last state to the first.
        #[serde(default)]
        wrap: bool,
    },
    GoToPreviousState {
        #[serde(default)]
        object: ItemId,
        #[serde(default)]
        wrap: bool,
    },
    GoToPreviousView,
    GoToNextView,
    /// Must pass [`crate::is_safe_file_path`].
    OpenFile {
        #[serde(default)]
        path: String,
    },
    ViewZoom {
        #[serde(default)]
        view: ViewZoom,
    },
}

impl ButtonAction {
    /// The serde `kind` (`goToPage`, …).
    pub fn kind(&self) -> &'static str {
        match self {
            ButtonAction::GoToPage { .. } => "goToPage",
            ButtonAction::GoToFirstPage { .. } => "goToFirstPage",
            ButtonAction::GoToLastPage { .. } => "goToLastPage",
            ButtonAction::GoToNextPage { .. } => "goToNextPage",
            ButtonAction::GoToPreviousPage { .. } => "goToPreviousPage",
            ButtonAction::GoToUrl { .. } => "goToUrl",
            ButtonAction::GoToDestination { .. } => "goToDestination",
            ButtonAction::ShowHide { .. } => "showHide",
            ButtonAction::GoToState { .. } => "goToState",
            ButtonAction::GoToNextState { .. } => "goToNextState",
            ButtonAction::GoToPreviousState { .. } => "goToPreviousState",
            ButtonAction::GoToPreviousView => "goToPreviousView",
            ButtonAction::GoToNextView => "goToNextView",
            ButtonAction::OpenFile { .. } => "openFile",
            ButtonAction::ViewZoom { .. } => "viewZoom",
        }
    }

    /// English label (the translation key).
    pub fn label(&self) -> &'static str {
        match self {
            ButtonAction::GoToPage { .. } => "Go To Page",
            ButtonAction::GoToFirstPage { .. } => "Go To First Page",
            ButtonAction::GoToLastPage { .. } => "Go To Last Page",
            ButtonAction::GoToNextPage { .. } => "Go To Next Page",
            ButtonAction::GoToPreviousPage { .. } => "Go To Previous Page",
            ButtonAction::GoToUrl { .. } => "Go To URL",
            ButtonAction::GoToDestination { .. } => "Go To Destination",
            ButtonAction::ShowHide { .. } => "Show/Hide Buttons and Forms",
            ButtonAction::GoToState { .. } => "Go To State",
            ButtonAction::GoToNextState { .. } => "Go To Next State",
            ButtonAction::GoToPreviousState { .. } => "Go To Previous State",
            ButtonAction::GoToPreviousView => "Go To Previous View",
            ButtonAction::GoToNextView => "Go To Next View",
            ButtonAction::OpenFile { .. } => "Open File",
            ButtonAction::ViewZoom { .. } => "View Zoom",
        }
    }

    /// The zoom of a page or destination action.
    pub fn zoom(&self) -> Option<Zoom> {
        match self {
            ButtonAction::GoToPage { zoom, .. }
            | ButtonAction::GoToFirstPage { zoom }
            | ButtonAction::GoToLastPage { zoom }
            | ButtonAction::GoToNextPage { zoom }
            | ButtonAction::GoToPreviousPage { zoom }
            | ButtonAction::GoToDestination { zoom, .. } => Some(*zoom),
            _ => None,
        }
    }

    /// Whether `target` carries this action kind in this build. A PDF carries a file path only as a
    /// file specification ([`crate::pdf_file_path`]), and nothing carries an address that fails
    /// [`crate::is_safe_link_url`] (a file can hold one); an Open File with no path, or a Go To URL
    /// with no address, stands for its kind.
    pub fn supported(&self, target: ExportTarget) -> bool {
        use ExportTarget::{Epub, EpubFixed, Html, Pdf, Preview};
        match self {
            ButtonAction::GoToPage { .. }
            | ButtonAction::GoToFirstPage { .. }
            | ButtonAction::GoToLastPage { .. }
            | ButtonAction::GoToNextPage { .. }
            | ButtonAction::GoToPreviousPage { .. } => matches!(target, Pdf | Preview),
            ButtonAction::GoToUrl { url } => matches!(target, Pdf | Preview) && (url.is_empty() || crate::is_safe_link_url(url)),
            ButtonAction::GoToDestination { document, .. } if document.is_empty() => matches!(target, Pdf | Preview),
            ButtonAction::GoToDestination { document, .. } => matches!(target, Pdf) && crate::pdf_file_path(document).is_some(),
            ButtonAction::ShowHide { .. } => matches!(target, Pdf | Preview),
            // PDF output of states comes with multi-state objects as PDF layers (EXP-P11).
            ButtonAction::GoToState { .. } | ButtonAction::GoToNextState { .. } | ButtonAction::GoToPreviousState { .. } => {
                matches!(target, Preview)
            }
            ButtonAction::GoToPreviousView | ButtonAction::GoToNextView => matches!(target, Pdf | Preview),
            ButtonAction::OpenFile { path } => matches!(target, Pdf) && (path.is_empty() || crate::pdf_file_path(path).is_some()),
            ButtonAction::ViewZoom { view } => match target {
                Pdf => true,
                Preview => view.is_zoom(),
                Epub | EpubFixed | Html => false,
            },
        }
    }

    /// The legacy single action this one is, if it is one of the six old kinds with no zoom.
    pub fn to_legacy(&self) -> Option<LegacyButtonAction> {
        Some(match self {
            ButtonAction::GoToPage { page, zoom: Zoom::Inherit } => LegacyButtonAction::GoToPage { page: *page },
            ButtonAction::GoToFirstPage { zoom: Zoom::Inherit } => LegacyButtonAction::GoToFirstPage,
            ButtonAction::GoToLastPage { zoom: Zoom::Inherit } => LegacyButtonAction::GoToLastPage,
            ButtonAction::GoToNextPage { zoom: Zoom::Inherit } => LegacyButtonAction::GoToNextPage,
            ButtonAction::GoToPreviousPage { zoom: Zoom::Inherit } => LegacyButtonAction::GoToPreviousPage,
            ButtonAction::GoToUrl { url } => LegacyButtonAction::GoToUrl { url: url.clone() },
            _ => return None,
        })
    }
}

impl From<LegacyButtonAction> for ButtonAction {
    fn from(a: LegacyButtonAction) -> Self {
        let zoom = Zoom::Inherit;
        match a {
            LegacyButtonAction::GoToPage { page } => ButtonAction::GoToPage { page, zoom },
            LegacyButtonAction::GoToFirstPage => ButtonAction::GoToFirstPage { zoom },
            LegacyButtonAction::GoToLastPage => ButtonAction::GoToLastPage { zoom },
            LegacyButtonAction::GoToNextPage => ButtonAction::GoToNextPage { zoom },
            LegacyButtonAction::GoToPreviousPage => ButtonAction::GoToPreviousPage { zoom },
            LegacyButtonAction::GoToUrl { url } => ButtonAction::GoToUrl { url },
        }
    }
}

/// A button's single On Release action as files stored it before events and action lists. It is
/// read on load (then migrated) and written beside the new data when a button fits it, so older
/// readers keep the action.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum LegacyButtonAction {
    GoToPage { page: usize },
    GoToFirstPage,
    GoToLastPage,
    GoToNextPage,
    GoToPreviousPage,
    GoToUrl { url: String },
}

impl Button {
    /// A button with one action on one event.
    pub fn single(event: ButtonEvent, action: ButtonAction) -> Self {
        Button { events: vec![EventActions { event, actions: vec![ActionEntry::new(action)] }] }
    }

    /// The actions of `event` (empty when it has none).
    pub fn actions(&self, event: ButtonEvent) -> &[ActionEntry] {
        self.events.iter().find(|e| e.event == event).map_or(&[], |e| &e.actions)
    }

    /// Replaces the actions of `event`, keeping the events in order; an empty list removes the
    /// event.
    pub fn set_actions(&mut self, event: ButtonEvent, actions: Vec<ActionEntry>) {
        self.events.retain(|e| e.event != event);
        if !actions.is_empty() {
            let at = self.events.partition_point(|e| e.event < event);
            self.events.insert(at, EventActions { event, actions });
        }
    }

    /// The enabled actions of On Release or Tap, then of On Release, in order: what a plain link
    /// and older readers carry.
    pub fn release_actions(&self) -> impl Iterator<Item = &ButtonAction> {
        self.events
            .iter()
            .filter(|e| matches!(e.event, ButtonEvent::ReleaseOrTap | ButtonEvent::Release))
            .flat_map(|e| &e.actions)
            .filter(|a| a.enabled)
            .map(|a| &a.action)
    }

    /// The legacy field for this button: when it is exactly one enabled action on On Release or
    /// Tap or On Release, of one of the six old kinds with no zoom.
    pub fn to_legacy(&self) -> Option<LegacyButtonAction> {
        let mut all = self.events.iter().flat_map(|e| e.actions.iter().map(move |a| (e.event, a)));
        let (event, only) = all.next()?;
        if all.next().is_some() || !only.enabled || !matches!(event, ButtonEvent::ReleaseOrTap | ButtonEvent::Release) {
            return None;
        }
        only.action.to_legacy()
    }
}

/// An output that carries button events and actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExportTarget {
    Pdf,
    /// Reflowable EPUB.
    Epub,
    /// Fixed-layout EPUB.
    EpubFixed,
    Html,
    Preview,
}

/// Why an action of [`button_issues`] won't run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IssueReason {
    /// Its event or kind is not carried by the target.
    Unsupported,
    /// Its target is gone: a page past the last (also the page after the last or before the first
    /// for Next and Previous Page on a button on that page), a Show/Hide object (or no longer a button or form
    /// field), a state object (or no longer multi-state, or the state index past its count), a
    /// text anchor (or one that no longer has the name the action was made with, see
    /// [`Document::destination_anchor`]), another document named by a path that is not a
    /// relative or local one ([`crate::is_safe_file_path`]), or no address at all.
    Broken,
    /// PDF only: its button, or an object it shows or hides, is on a parent page or anchored in
    /// text. The PDF gives such items no widget, link or show/hide group.
    Placement,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ButtonIssue {
    /// The button or form field.
    pub id: ItemId,
    pub event: ButtonEvent,
    /// Index in the event's action list.
    pub index: usize,
    /// The action's serde kind ([`ButtonAction::kind`]).
    pub kind: &'static str,
    pub reason: IssueReason,
}

/// Every enabled button action that won't run in `target`, in page order, then event order, then
/// list order. A broken action is reported as broken whether or not `target` carries it, so each
/// action is listed once.
pub fn button_issues(doc: &Document, target: ExportTarget) -> Vec<ButtonIssue> {
    let mut items: Vec<&Item> = Vec::new();
    for sp in doc.spreads.iter().chain(doc.parents.iter()) {
        for it in &sp.items {
            it.walk(&mut |i| items.push(i));
        }
    }
    let anchored = doc.anchored_items();
    items.extend(anchored.iter().map(|(_, i)| *i));
    let by_id: HashMap<ItemId, &Item> = items.iter().map(|i| (i.id, *i)).collect();
    // Buttons by page: an anchored one is on the page of its story's first frame; those on no
    // page (parent pages, the pasteboard) come last. The sort is stable, so ties keep the walk's order.
    let owners: HashMap<ItemId, StoryId> = anchored.iter().map(|(sid, i)| (i.id, *sid)).collect();
    let mut buttons: Vec<(usize, &Item)> = items
        .iter()
        .filter(|i| i.button.is_some())
        .map(|i| {
            let page = match owners.get(&i.id) {
                Some(sid) => doc.story_page(*sid),
                None => doc.page_of_item(i.id),
            };
            (page.unwrap_or(usize::MAX), *i)
        })
        .collect();
    buttons.sort_by_key(|(page, _)| *page);
    let mut unplaced: HashSet<ItemId> = HashSet::new();
    if target == ExportTarget::Pdf {
        unplaced.extend(owners.keys());
        for it in doc.parents.iter().flat_map(|sp| &sp.items) {
            it.walk(&mut |i| {
                unplaced.insert(i.id);
            });
        }
    }
    let left_out = |it: &Item, a: &ButtonAction| {
        unplaced.contains(&it.id) || matches!(a, ButtonAction::ShowHide { targets } if targets.iter().any(|t| unplaced.contains(&t.id)))
    };
    // `page`: the button's own page (`usize::MAX` for none), which Next and Previous Page count from.
    let broken = |page: usize, a: &ButtonAction| match a {
        ButtonAction::GoToDestination { anchor, document, anchor_name, .. } => {
            if document.is_empty() {
                doc.destination_anchor(*anchor, anchor_name).is_none()
            } else {
                // A path the export won't write (a network share or URL) is left out of it.
                anchor_name.is_empty() || !crate::is_safe_file_path(document)
            }
        }
        // A target that stopped being a button or form field is gone for every target, as for authoring.
        ButtonAction::ShowHide { targets } => targets.iter().any(|t| !by_id.get(&t.id).is_some_and(|it| it.is_visibility_target())),
        ButtonAction::GoToPage { page, .. } => *page >= doc.page_count(),
        ButtonAction::GoToNextPage { .. } => page != usize::MAX && page.saturating_add(1) >= doc.page_count(),
        ButtonAction::GoToPreviousPage { .. } => page == 0,
        ButtonAction::GoToState { object, state } => by_id.get(object).is_none_or(|o| *state >= o.states.len()),
        ButtonAction::GoToNextState { object, .. } | ButtonAction::GoToPreviousState { object, .. } => {
            by_id.get(object).is_none_or(|o| o.states.is_empty())
        }
        ButtonAction::GoToUrl { url } => url.is_empty(),
        _ => false,
    };
    let mut out = Vec::new();
    for (page, it) in buttons {
        let Some(b) = &it.button else { continue };
        for e in &b.events {
            for (index, a) in e.actions.iter().enumerate().filter(|(_, a)| a.enabled) {
                let reason = if broken(page, &a.action) {
                    IssueReason::Broken
                } else if !e.event.supported(target) || !a.action.supported(target) {
                    IssueReason::Unsupported
                } else if left_out(it, &a.action) {
                    IssueReason::Placement
                } else {
                    continue;
                };
                out.push(ButtonIssue { id: it.id, event: e.event, index, kind: a.action.kind(), reason });
            }
        }
    }
    out
}

impl Item {
    /// Whether a Show/Hide action may name this object: a button or form field.
    pub fn is_visibility_target(&self) -> bool {
        self.button.is_some() || self.form_field.is_some()
    }
}

impl Document {
    /// The text anchor a Go To Destination in this document goes to: anchor `id`, while it still
    /// has the name `name` the action was made with. A deleted anchor's id goes to the next anchor
    /// made in its story, so the id alone could name that other anchor.
    pub fn destination_anchor(&self, id: u64, name: &str) -> Option<&crate::TextAnchor> {
        self.anchor(id).filter(|a| a.name == name)
    }

    /// The page item `id` sits on: its own, or for an item anchored in text, the page of its
    /// story's first frame. None on parent pages and the pasteboard.
    pub fn page_of_placed_item(&self, id: ItemId) -> Option<usize> {
        if self.find(id).is_some() {
            return self.page_of_item(id);
        }
        let (sid, _) = self.anchored_items().into_iter().find(|(_, it)| it.id == id)?;
        self.story_page(sid)
    }

    /// The page of the first frame of story `sid`.
    fn story_page(&self, sid: StoryId) -> Option<usize> {
        self.story(sid).and_then(|st| st.frames.first()).and_then(|f| self.page_of_item(*f))
    }

    /// Turns each legacy `button` value read from a file into an On Release or Tap action. A
    /// file that also has `buttonEvents` keeps those.
    pub fn migrate_legacy_buttons(&mut self) {
        self.update_placed_items(
            |it| it.legacy_button.is_some(),
            |it| {
                if let Some(old) = it.legacy_button.take()
                    && it.button.is_none()
                {
                    it.button = Some(Button::single(ButtonEvent::ReleaseOrTap, (*old).into()));
                }
            },
        );
    }

    /// Sets the legacy `button` field on every button that fits it, so older readers keep its
    /// action. Only for the copy that is written.
    pub fn write_legacy_buttons(&mut self) {
        self.update_placed_items(
            |it| it.button.is_some(),
            |it| {
                it.legacy_button = it.button.as_ref().and_then(Button::to_legacy).map(Box::new);
            },
        );
    }
}
