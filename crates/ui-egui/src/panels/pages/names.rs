//! Select by Name in the Pages panel: the page thumbnails and the parents, as a list or as tiles.
//!
//! [`NameSelect`] arms and disarms them as it does the list panels. The thumbnails and the tiles are no framework list,
//! so while they are armed the panel shows a focus stop of its own ([`Letters`]) that takes what is typed, and matches it
//! with the framework's [`TypeAhead`], as its lists do.

use std::borrow::Cow;
use std::sync::Arc;

use craft_behavior::{Metrics, Selection, Sense, TypeAhead};
use craft_ui_widgets::contract::{Common, Component, Cx, Focus as _, NoValue, Outcome, Politeness, Props as _, Role, Show as _, announce};
use craft_ui_widgets::layout::measure_slot;
use craft_ui_widgets::runtime::env::Env;
use craft_ui_widgets::runtime::focus::{self, KeyUse};
use craft_ui_widgets::runtime::frame;
use craft_ui_widgets::runtime::keys::{Intent, with_window_intents};
use craft_ui_widgets::style::{ComponentStyle, FocusLook, StyleCx};
use egui::{Id, Rect, Ui, vec2};

use super::ROW_H;
use crate::DesignApp;
use crate::i18n::tr;
use crate::list_select::NameSelect;

/// A part of the Pages panel whose entries are selected by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum NamedList {
    Pages,
    Parents,
}

/// What Select by Name asks of the thumbnails or tiles in this pass.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Naming {
    /// The pass's press or Escape is Select by Name's own: nothing is clicked or dragged by it.
    pub held: bool,
    /// The entry a typed name selected in this pass, to bring into view.
    pub reveal: Option<usize>,
}

/// Select by Name of one part of the panel, for the pass that shows it: [`Self::begin`] before its entries,
/// [`Self::end`] after them.
pub(super) struct ByName {
    /// The focus stop that takes the letters.
    pub list: Id,
    /// Where the entries are shown: the part's room, less the caption while armed.
    pub rect: Rect,
    /// [`Naming::held`].
    pub held: bool,
    names: NameSelect,
    lang: String,
    /// The pass's Escape disarmed the part.
    stopped: bool,
}

impl ByName {
    /// Arms or disarms `part`, which is `height` high at the cursor of `ui`, by the pass's input and its menu's row.
    pub(super) fn begin(app: &mut DesignApp, ui: &mut Ui, part: NamedList, height: f32) -> ByName {
        let ctx = ui.ctx().clone();
        let lang = app.ui.language.clone();
        let doc = app.session.active().map(|st| (st.uid, st.identity_epoch));
        // The parents' list and their tiles are different components, so each has an id of its own.
        let tiles = part == NamedList::Parents && !app.ui.pages_panel.parents_vertical;
        let list = Id::unique(("pages_by_name", part, tiles, doc));
        let mut names = NameSelect::load(&ctx, list, &lang);
        let room = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), height));
        let shown = above_caption(&mut names, ui, room);
        let armed = names.armed();
        let held = names.before(ui, shown, list);
        let stopped = held && armed && !names.armed();
        if app.ui.pages_select_by_name == Some(part) {
            app.ui.pages_select_by_name = None;
            names.arm(&ctx, list);
        }
        let rect = above_caption(&mut names, ui, room);
        ByName { list, rect, held, names, lang, stopped }
    }

    pub(super) fn armed(&self) -> bool {
        self.names.armed()
    }

    /// Shows the stop that takes the letters while the part is armed, named `name`, and returns the entry they pick of
    /// `len`: `label` is the text of an entry, empty for one that is not picked by name, and `from` the selected entry,
    /// which the search goes on from.
    pub(super) fn typed(
        &mut self,
        ui: &mut Ui,
        name: &str,
        len: usize,
        label: impl Fn(usize) -> String,
        from: impl FnOnce() -> Option<usize>,
    ) -> Option<usize> {
        let ctx = ui.ctx().clone();
        // After Escape the stop stays while it has the focus, as a list keeps the focus it was armed with.
        if !self.names.armed() && !focus::has(&ctx, self.list) {
            return None;
        }
        let typed = Letters::new(tr(&self.lang, name), self.names.armed()).id(self.list).show_at(ui, self.rect).typed;
        if typed.is_empty() {
            return None;
        }
        let memory = self.list.with("typing");
        let mut typing: TypeAhead = ctx.data(|d| d.get_temp(memory)).unwrap_or_default();
        let (folder, now) = (Env::of(ui).folder(), frame::clock(&ctx));
        let (mut lead, mut picked) = (from(), None);
        for text in typed {
            let mut prefix = String::new();
            for letter in text.chars() {
                typing.push(letter, now).clone_into(&mut prefix);
            }
            if let Some(at) = pick(&prefix, lead, len, &label, |text| folder.key(text)) {
                lead = Some(at);
                picked = lead;
            }
        }
        ctx.data_mut(|d| d.insert_temp(memory, typing));
        picked
    }

    /// Tells a screen reader, whose focus is on the stop, that `entry` was selected.
    pub(super) fn say_selected(&self, ui: &Ui, entry: &str) {
        announce(ui.ctx(), format!("{entry}, {}", tr(&self.lang, "selected")), Politeness::Polite);
    }

    /// After the entries: the caption while armed.
    pub(super) fn end(mut self, ui: &mut Ui) {
        if self.names.armed() {
            caption(&mut self.names, ui);
        }
        // The Escape is used up: left over, it would go on to the window and pick the Selection tool.
        if self.stopped {
            with_window_intents(ui.ctx(), false, |window| window.take(Intent::Cancel));
        }
        self.names.keep(ui.ctx());
    }
}

/// The entry `typed` picks of `len`, searched on from `from`: one named exactly that, else one whose name starts with it,
/// else what [`TypeAhead`] picks. Its own rule alone reads a repeated character as "the next match", so 2, 2 in a long
/// document would stop at page 20, and 3 on page 10 would go to page 30.
fn pick(typed: &str, from: Option<usize>, len: usize, label: impl Fn(usize) -> String, fold: impl Fn(&str) -> String) -> Option<usize> {
    let whole = fold(typed);
    if len == 0 || whole.is_empty() {
        return None;
    }
    // One character goes on to the next match, more of them may still mean the entry selected so far.
    let one = whole.chars().count() == 1;
    let start = from.map_or(0, |at| if one { at.saturating_add(1) } else { at }) % len;
    let search = |fits: &dyn Fn(&str) -> bool| (0..len).map(|offset| (start + offset) % len).find(|&at| fits(&fold(&label(at))));
    search(&|name| name == whole)
        .or_else(|| if one { None } else { search(&|name| name.starts_with(&whole)) })
        .or_else(|| TypeAhead::pick(typed, from, len, |at| Cow::Owned(label(at)), &fold))
}

/// `room` without the strip the caption takes under the entries while they are armed. A row of entries stays.
fn above_caption(names: &mut NameSelect, ui: &mut Ui, room: Rect) -> Rect {
    if !names.armed() {
        return room;
    }
    let strip = measure_slot(ui, room.width(), |ui| caption(names, ui)).y;
    let height = (room.height() - strip).max(room.height().min(ROW_H));
    Rect::from_min_size(room.min, vec2(room.width(), height))
}

fn caption(names: &mut NameSelect, ui: &mut Ui) {
    names.after::<(), ()>(ui, false, Selection::default(), &mut Selection::default(), &mut Vec::new());
}

/// The focus stop of armed thumbnails or tiles, behind them: it reports what is typed while it has the focus.
#[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
struct Letters {
    #[common]
    common: Common,
    armed: bool,
    typed: Vec<Arc<str>>,
}

impl Letters {
    fn new(name: &str, armed: bool) -> Self {
        Letters { common: Common::new(), armed, typed: Vec::new() }.label(name.to_owned())
    }
}

#[derive(Clone, Debug, PartialEq)]
struct LettersStyle {
    focus: FocusLook,
}

impl ComponentStyle for LettersStyle {
    fn focus(&self) -> Option<&FocusLook> {
        Some(&self.focus)
    }

    fn metrics(&self) -> Metrics {
        Metrics::new()
    }
}

#[derive(Debug)]
struct LettersOutput {
    response: egui::Response,
    typed: Vec<Arc<str>>,
}

impl Outcome for LettersOutput {
    type Value = NoValue;

    fn response(&self) -> &egui::Response {
        &self.response
    }
}

impl Component for Letters {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const PARTS: bool = false;
    type Style = LettersStyle;
    type Output = LettersOutput;

    fn style(cx: &StyleCx<'_>, _: LettersStyleKey) -> LettersStyle {
        LettersStyle { focus: cx.focus_look() }
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS
    }

    fn keys(&self) -> KeyUse {
        if self.armed { Self::KEYS.with_type_ahead() } else { Self::KEYS }
    }

    /// Enter and Space act on nothing here: a thumbnail or a tile takes them when it has the focus itself.
    fn activated(&self, _: &Cx<'_, Self>) -> bool {
        false
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        while let Some(text) = cx.intents().take_text() {
            self.typed.push(text);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> LettersOutput {
        LettersOutput { response: cx.response.clone(), typed: self.typed }
    }
}

#[cfg(test)]
mod tests {
    use super::pick;

    /// The entry reached by typing `text` one character after the other from entry `from`.
    fn typed(text: &str, from: usize, names: &[String]) -> usize {
        let mut lead = Some(from);
        for end in 1..=text.len() {
            lead = pick(&text[..end], lead, names.len(), |at| names[at].clone(), str::to_lowercase).or(lead);
        }
        lead.unwrap()
    }

    #[test]
    fn a_whole_name_is_picked_from_anywhere_and_a_repeated_letter_still_cycles() {
        let pages: Vec<String> = (1..=130).map(|n| n.to_string()).collect();
        for from in [0, 1, 9, 21, 129] {
            for n in ["22", "33", "111", "10", "12", "7"] {
                assert_eq!(pages[typed(n, from, &pages)], n, "{n} from page {}", pages[from]);
            }
        }
        let parents = ["B-Chapter", "A-Parent", "B-Opener"].map(String::from);
        assert_eq!([typed("b", 1, &parents), typed("bb", 1, &parents)], [2, 0]);
    }
}
