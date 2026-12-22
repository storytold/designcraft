//! The button preview: what pressing a button would do, run on a state held beside the document.
//! Pages turned, objects shown or hidden and states switched live here, never in the document, so
//! a press adds no undo step, keeps the revision and leaves the document unmodified.

use std::collections::HashMap;
use std::sync::Arc;

use designcraft_compose::Cache;
use designcraft_doc::{ButtonAction, ButtonEvent, Document, ExportTarget, Item, ItemId, ViewZoom, Zoom};
use serde::Serialize;
use serde_json::{Value, json};

use crate::Session;

/// The item `id`, on a spread or anchored in text.
fn find(doc: &Document, id: ItemId) -> Option<&Item> {
    doc.item(id).or_else(|| doc.anchored_item(id))
}

/// How many page visits Previous View can step back through.
const HISTORY_LIMIT: usize = 256;

/// What a press asks of the viewer. The runtime opens nothing and moves no view itself.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Effect {
    /// Show this 0-based page.
    GoToPage {
        page: usize,
        zoom: Zoom,
    },
    /// Open this address, which passes [`designcraft_doc::is_safe_link_url`].
    OpenUrl {
        url: String,
    },
    Zoom {
        view: ViewZoom,
    },
    /// The action at `index` of the event's list did not run; the rest of the list did.
    Skipped {
        index: usize,
        kind: &'static str,
        reason: SkipReason,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SkipReason {
    /// The preview can't carry the action or its event (`ExportTarget::Preview`), or the action's address is unsafe.
    Unsupported,
    /// What the action names is gone: an object, a text anchor, a state or an address.
    Broken,
    /// The page it goes to doesn't exist: next page on the last page, previous on the first.
    NoPage,
    /// No view before (Previous View) or after (Next View) the current one.
    NoView,
    /// The button itself is hidden in the preview, and a viewer can't press what it doesn't show.
    Hidden,
}

/// One open document's preview. `shown` and `states` hold only what presses changed; everything
/// else reads from the document, so edits made while the preview runs show in it.
#[derive(Clone, Debug)]
pub struct ButtonRuntime {
    shown: HashMap<ItemId, bool>,
    states: HashMap<ItemId, usize>,
    page: usize,
    /// Pages visited, for Previous View and Next View; `cursor` is the current one.
    history: Vec<usize>,
    cursor: usize,
}

impl Default for ButtonRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl ButtonRuntime {
    /// The document's own state, on the first page.
    pub fn new() -> Self {
        Self::starting_on(0)
    }

    /// The document's own state, on page index `page`.
    pub fn starting_on(page: usize) -> Self {
        ButtonRuntime { shown: HashMap::new(), states: HashMap::new(), page, history: vec![page], cursor: 0 }
    }

    /// Whether the preview shows `it`. Hidden Until Triggered counts only on buttons, form fields
    /// and multi-state objects.
    pub fn is_shown(&self, it: &Item) -> bool {
        let triggered_kind = it.button.is_some() || it.form_field.is_some() || !it.states.is_empty();
        self.shown.get(&it.id).copied().unwrap_or(!(triggered_kind && it.hidden_until_triggered))
    }

    /// The state the preview shows of a multi-state object; None for other objects.
    pub fn state_of(&self, it: &Item) -> Option<usize> {
        let last = it.states.len().checked_sub(1)?;
        Some(self.states.get(&it.id).copied().unwrap_or(it.active_state).min(last))
    }

    /// Drop the overrides of objects `doc` no longer holds. Undo can remove an object and then
    /// give its id to a new one, which must not inherit the old object's preview state.
    pub fn forget_missing(&mut self, doc: &Document) {
        self.shown.retain(|id, _| find(doc, *id).is_some());
        self.states.retain(|id, _| find(doc, *id).is_some());
    }

    /// Run the enabled actions of `id`'s `event` list in order; none of them when the preview hides the button.
    pub fn press(&mut self, doc: &Document, cache: &Cache, id: ItemId, event: ButtonEvent) -> Vec<Effect> {
        let Some(it) = find(doc, id) else { return Vec::new() };
        let Some(list) = it.button.as_ref().and_then(|b| b.events.iter().find(|e| e.event == event)) else {
            return Vec::new();
        };
        // Hidden as [`ButtonRuntime::apply`] draws it.
        let hidden = !self.is_shown(it) || it.hidden;
        let event_supported = event.supported(ExportTarget::Preview);
        // Next and Previous Page count from the button's own page.
        let own_page = doc.page_of_placed_item(id).unwrap_or(self.page);
        let pages = doc.page_count();
        let mut effects = Vec::new();
        for (index, entry) in list.actions.iter().enumerate() {
            if !entry.enabled {
                continue;
            }
            let action = &entry.action;
            let skip = |reason| Effect::Skipped { index, kind: action.kind(), reason };
            if hidden {
                effects.push(skip(SkipReason::Hidden));
                continue;
            }
            if !event_supported || !action.supported(ExportTarget::Preview) {
                effects.push(skip(SkipReason::Unsupported));
                continue;
            }
            let page_in = |p: Option<usize>| p.filter(|p| *p < pages);
            let effect = match action {
                ButtonAction::GoToPage { page, zoom, .. } => self.go(page_in(Some(*page)), *zoom).ok_or(SkipReason::NoPage),
                ButtonAction::GoToFirstPage { zoom, .. } => self.go(page_in(Some(0)), *zoom).ok_or(SkipReason::NoPage),
                ButtonAction::GoToLastPage { zoom, .. } => self.go(page_in(pages.checked_sub(1)), *zoom).ok_or(SkipReason::NoPage),
                ButtonAction::GoToNextPage { zoom, .. } => self.go(page_in(own_page.checked_add(1)), *zoom).ok_or(SkipReason::NoPage),
                ButtonAction::GoToPreviousPage { zoom, .. } => self.go(page_in(own_page.checked_sub(1)), *zoom).ok_or(SkipReason::NoPage),
                // `supported(Preview)` is false for an unsafe address, so only an empty one is refused here.
                ButtonAction::GoToUrl { url } if !designcraft_doc::is_safe_link_url(url) => Err(SkipReason::Broken),
                ButtonAction::GoToUrl { url } => Ok(Some(Effect::OpenUrl { url: url.clone() })),
                ButtonAction::GoToDestination { anchor, anchor_name, zoom, .. } => {
                    // Other documents are unsupported here (above), so the anchor is this document's.
                    match doc.destination_anchor(*anchor, anchor_name).and_then(|a| cache.xref_index(doc).page_index(a.id)) {
                        Some(p) => self.go(page_in(Some(p)), *zoom).ok_or(SkipReason::NoPage),
                        None => Err(SkipReason::Broken),
                    }
                }
                ButtonAction::ShowHide { targets, .. } => {
                    if targets.iter().any(|t| !find(doc, t.id).is_some_and(Item::is_visibility_target)) {
                        Err(SkipReason::Broken)
                    } else {
                        for t in targets {
                            self.shown.insert(t.id, t.show);
                        }
                        Ok(None)
                    }
                }
                ButtonAction::GoToState { object, state, .. } => match find(doc, *object) {
                    Some(it) if *state < it.states.len() => {
                        self.set_state(it, *state);
                        Ok(None)
                    }
                    _ => Err(SkipReason::Broken),
                },
                ButtonAction::GoToNextState { object, wrap, .. } => self.step_state(doc, *object, true, *wrap),
                ButtonAction::GoToPreviousState { object, wrap, .. } => self.step_state(doc, *object, false, *wrap),
                ButtonAction::GoToPreviousView => self.view(self.cursor.checked_sub(1), pages).ok_or(SkipReason::NoView),
                ButtonAction::GoToNextView => self.view(self.cursor.checked_add(1), pages).ok_or(SkipReason::NoView),
                ButtonAction::ViewZoom { view, .. } => Ok(Some(Effect::Zoom { view: *view })),
                // `supported(Preview)` is false for Open File, so this arm only keeps the match whole.
                ButtonAction::OpenFile { .. } => Err(SkipReason::Unsupported),
            };
            match effect {
                Ok(Some(e)) => effects.push(e),
                Ok(None) => {}
                Err(reason) => effects.push(skip(reason)),
            }
        }
        effects
    }

    /// Turn to `page` and record the visit, dropping the views after the current one.
    fn go(&mut self, page: Option<usize>, zoom: Zoom) -> Option<Option<Effect>> {
        let page = page?;
        self.page = page;
        self.history.truncate(self.cursor + 1);
        self.history.push(page);
        if self.history.len() > HISTORY_LIMIT {
            self.history.remove(0);
        }
        self.cursor = self.history.len() - 1;
        Some(Some(Effect::GoToPage { page, zoom }))
    }

    /// Move to the visit at `cursor` without recording a new one. A visit to a page deleted since
    /// (one of `pages` no longer) is not a view to go to.
    fn view(&mut self, cursor: Option<usize>, pages: usize) -> Option<Option<Effect>> {
        let cursor = self.view_at(cursor, pages)?;
        self.cursor = cursor;
        self.page = self.history[cursor];
        Some(Some(Effect::GoToPage { page: self.page, zoom: Zoom::Inherit }))
    }

    /// `cursor` when its visit is to one of `pages`.
    fn view_at(&self, cursor: Option<usize>, pages: usize) -> Option<usize> {
        cursor.filter(|c| self.history.get(*c).is_some_and(|p| *p < pages))
    }

    /// A state action also shows a multi-state object that was hidden.
    fn set_state(&mut self, it: &Item, state: usize) {
        self.states.insert(it.id, state);
        if !self.is_shown(it) {
            self.shown.insert(it.id, true);
        }
    }

    /// One state forward or back; without `wrap` it stops at the last or first state.
    fn step_state(&mut self, doc: &Document, object: ItemId, forward: bool, wrap: bool) -> Result<Option<Effect>, SkipReason> {
        let it = find(doc, object).ok_or(SkipReason::Broken)?;
        let cur = self.state_of(it).ok_or(SkipReason::Broken)?;
        let n = it.states.len();
        let next = match (forward, wrap) {
            (true, false) => (cur + 1).min(n - 1),
            (true, true) => (cur + 1) % n,
            (false, false) => cur.saturating_sub(1),
            (false, true) => (cur + n - 1) % n,
        };
        self.set_state(it, next);
        Ok(None)
    }

    /// `button.previewState`: the page, every button, field or multi-state object's visibility
    /// that Hidden Until Triggered or a press decides, every multi-state object's state, and
    /// whether Previous View and Next View can move.
    pub fn snapshot(&self, doc: &Document) -> Value {
        let mut shown = serde_json::Map::new();
        let mut states = serde_json::Map::new();
        // Every object `apply` can change, parent pages included.
        for it in doc.placed_items() {
            if it.hidden_until_triggered || self.shown.contains_key(&it.id) {
                shown.insert(it.id.0.to_string(), json!(self.is_shown(it)));
            }
            if let Some(s) = self.state_of(it) {
                states.insert(it.id.0.to_string(), json!(s));
            }
        }
        json!({
            // The current page may have been deleted since it was turned to.
            "page": self.page.min(doc.page_count().saturating_sub(1)),
            "shown": shown,
            "states": states,
            "canGoBack": self.view_at(self.cursor.checked_sub(1), doc.page_count()).is_some(),
            "canGoForward": self.view_at(self.cursor.checked_add(1), doc.page_count()).is_some(),
        })
    }

    /// `doc` as the preview shows it: hidden objects marked hidden and each multi-state object on
    /// its preview state. The document itself when the preview changes nothing.
    pub fn apply(&self, doc: &Arc<Document>) -> Arc<Document> {
        let differs = |it: &Item| (!self.is_shown(it) && !it.hidden) || self.state_of(it).is_some_and(|s| s != it.active_state);
        // A document clone shares its spreads and stories; `update_placed_items` copies only what it changes.
        let mut d = (**doc).clone();
        let changed = d.update_placed_items(differs, |it| {
            if !self.is_shown(it) {
                it.hidden = true;
            }
            if let Some(s) = self.state_of(it) {
                it.active_state = s;
            }
        });
        if changed == 0 { Arc::clone(doc) } else { Arc::new(d) }
    }
}

impl Session {
    /// The active document as the button preview shows it (see [`ButtonRuntime::apply`]). Before
    /// any press, Hidden Until Triggered objects are already hidden.
    pub fn preview_document(&self) -> Option<Arc<Document>> {
        let st = self.active()?;
        Some(match &st.button_runtime {
            Some(rt) => rt.apply(&st.doc),
            None => ButtonRuntime::new().apply(&st.doc),
        })
    }
}
