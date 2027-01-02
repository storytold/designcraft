//! The selection of the list panels (styles, swatches, layers): several rows per document, each document keeping its
//! own, in the order the user picked them, and select-by-name (typed letters pick a row while the list is armed).
//!
//! A panel adopts it in four steps: show its list through [`multi`], bind the list to
//! `store.of(doc).bound()`, call [`ListSelection::settle`] right after the list, and build its commands from
//! [`ListSelection::keys`] or [`ListSelection::targets`].

use std::collections::HashMap;
use std::hash::Hash;

use craft_behavior::Selection;
use craft_ui_widgets::contract::{CollectionEvent, Politeness, Props as _, SelectMode, Show as _, Sizing};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::list::List;
use craft_ui_widgets::runtime::focus::{self, FocusTarget};
use craft_ui_widgets::style::TypeRole;
use designcraft_doc::{LayerId, StyleKind};
use designcraft_engine::trapping;
use serde_json::{Value, json};

use crate::panels::styles::StyleRow;
use crate::panels::swatches::RowKey;

/// The caption under an armed list, also announced when it arms.
pub const TYPE_A_NAME: &str = "Type a name to select it. Esc stops.";
/// The context-menu item that arms select-by-name.
pub const SELECT_BY_NAME: &str = "Select by Name";
/// The status line when Enter would apply with several rows selected.
pub const SELECT_ONE_TO_APPLY: &str = "Select one item to apply it.";

/// A document as the panels tell them apart: `(uid, identity_epoch)`.
pub type DocKey = (u64, u64);

/// The rows one list has selected, per document.
#[derive(Clone, Debug)]
pub struct ListSelection<K> {
    /// The document `selection` and `order` belong to: the one the panel shows.
    doc: Option<DocKey>,
    selection: Selection<K>,
    /// The selected keys in the order the user picked them.
    order: Vec<K>,
    /// The selections of the other documents picked in, while the panel shows another one. A closed document's entry
    /// is never shown again: a reopened document has a new uid.
    kept: Vec<(DocKey, Selection<K>, Vec<K>)>,
}

impl<K> Default for ListSelection<K> {
    fn default() -> Self {
        ListSelection { doc: None, selection: Selection::default(), order: Vec::new(), kept: Vec::new() }
    }
}

impl<K: Clone + Eq + Hash> ListSelection<K> {
    /// The selection in `doc`: what was picked there, empty for a document nothing was picked in.
    pub fn of(&mut self, doc: DocKey) -> &mut Self {
        if self.doc == Some(doc) {
            return self;
        }
        if let Some(shown) = self.doc
            && !self.selection.items.is_empty()
        {
            self.kept.push((shown, std::mem::take(&mut self.selection), std::mem::take(&mut self.order)));
        }
        match self.kept.iter().position(|(kept, ..)| *kept == doc) {
            Some(at) => {
                let (_, selection, order) = self.kept.swap_remove(at);
                self.selection = selection;
                self.order = order;
            }
            None => {
                self.selection = Selection::default();
                self.order.clear();
            }
        }
        self.doc = Some(doc);
        self
    }

    /// Forgets the selections of documents `live` no longer lists: closed ones, and old identities of one reloaded.
    fn retain_docs(&mut self, live: &[DocKey]) {
        self.kept.retain(|(doc, ..)| live.contains(doc));
        if self.doc.is_some_and(|doc| !live.contains(&doc)) {
            self.doc = None;
            self.selection = Selection::default();
            self.order.clear();
        }
    }

    /// The selection a list binds (`List::selection(Bind::bound(..))`). Call [`Self::settle`] after the list.
    pub fn bound(&mut self) -> &mut Selection<K> {
        &mut self.selection
    }

    /// After the list: drops the keys `exists` refuses (rows deleted, renamed or gone with their document), brings the
    /// pick order up to date, and moves a lead or anchor that left to the last key still picked.
    pub fn settle(&mut self, exists: impl Fn(&K) -> bool) {
        self.selection.items.retain(|key| exists(key));
        self.sync();
    }

    /// The selected keys in pick order.
    pub fn keys(&self) -> &[K] {
        &self.order
    }

    /// The selected keys in the order `display` lists them.
    pub fn keys_in(&self, display: impl IntoIterator<Item = K>) -> Vec<K> {
        display.into_iter().filter(|key| self.contains(key)).collect()
    }

    /// The earliest key still selected.
    pub fn first_picked(&self) -> Option<&K> {
        self.order.first()
    }

    pub fn lead(&self) -> Option<&K> {
        self.selection.lead.as_ref()
    }

    pub fn contains(&self, key: &K) -> bool {
        self.selection.items.contains(key)
    }

    pub fn len(&self) -> usize {
        self.selection.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.selection.items.is_empty()
    }

    /// Selects `keys` in that pick order, as a panel command does (Select All Unused); the last is the lead.
    pub fn set(&mut self, keys: Vec<K>) {
        let mut unique: Vec<K> = Vec::with_capacity(keys.len());
        for key in keys {
            if !unique.contains(&key) {
                unique.push(key);
            }
        }
        let (anchor, lead) = (unique.first().cloned(), unique.last().cloned());
        self.order = unique.clone();
        self.selection = Selection::new(unique, lead, anchor);
    }

    pub fn clear(&mut self) {
        self.selection = Selection::default();
        self.order.clear();
    }

    /// A row renamed from the panel: the selection follows it.
    pub fn rename(&mut self, from: &K, to: K) {
        let swap = |key: &mut K| {
            if key == from {
                *key = to.clone();
            }
        };
        self.selection.items.iter_mut().for_each(swap);
        self.order.iter_mut().for_each(swap);
        self.selection.lead.iter_mut().for_each(swap);
        self.selection.anchor.iter_mut().for_each(swap);
    }

    /// The menu's targets: every selected key of `kind` when `row` is selected, else `row`.
    pub fn targets<T>(&self, row: &K, kind: impl Fn(&K) -> Option<T>) -> Vec<T> {
        if self.contains(row) { self.order.iter().filter_map(kind).collect() } else { kind(row).into_iter().collect() }
    }

    /// The keys of `doc` in pick order, also when they are kept while the panel last showed another document. For
    /// reports, without switching documents.
    pub fn keys_of(&self, doc: Option<DocKey>) -> &[K] {
        let Some(doc) = doc else { return &[] };
        if self.doc == Some(doc) {
            return &self.order;
        }
        self.kept.iter().find(|(kept, ..)| *kept == doc).map_or(&[], |(_, _, order)| order.as_slice())
    }

    /// The pick order after the list changed the items: keys still selected keep their place, new ones follow in the
    /// order the change listed them (a toggle appends, a range lists from its anchor).
    fn sync(&mut self) {
        let items = &self.selection.items;
        self.order.retain(|key| items.contains(key));
        for key in items {
            if !self.order.contains(key) {
                self.order.push(key.clone());
            }
        }
        let last = self.order.last().cloned();
        if self.selection.lead.as_ref().is_some_and(|lead| !items.contains(lead)) {
            self.selection.lead = last.clone();
        }
        if self.selection.anchor.as_ref().is_some_and(|anchor| !items.contains(anchor)) {
            self.selection.anchor = last;
        }
    }
}

/// The selections of the list panels; UI state, never saved.
#[derive(Clone, Debug, Default)]
pub struct ListSelections {
    pub paragraph_styles: ListSelection<StyleRow>,
    pub character_styles: ListSelection<StyleRow>,
    pub object_styles: ListSelection<StyleRow>,
    pub cell_styles: ListSelection<StyleRow>,
    pub table_styles: ListSelection<StyleRow>,
    pub trap_presets: ListSelection<String>,
    pub swatches: ListSelection<RowKey>,
    /// Layer rows only. What they were picked over, per document, is in `layer_picks`.
    pub layers: ListSelection<LayerId>,
    pub layer_picks: HashMap<DocKey, LayerPick>,
}

/// What a document's picked layer rows were picked over: the Layers list shows them until either changes.
#[derive(Clone, Debug, Default)]
pub struct LayerPick {
    /// The engine's object selection at the pick.
    pub over: Vec<u64>,
    /// The active layer the pick made: its lead.
    pub active: Option<LayerId>,
}

impl LayerPick {
    /// Whether picked layer rows still show: neither the object selection nor the active layer changed since the pick.
    pub fn holds(&self, over: &[u64], active: LayerId) -> bool {
        self.over == over && self.active.is_none_or(|picked| picked == active)
    }
}

impl ListSelections {
    /// The rows of the style panel of `kind`.
    pub fn styles(&mut self, kind: StyleKind) -> &mut ListSelection<StyleRow> {
        match kind {
            StyleKind::Paragraph => &mut self.paragraph_styles,
            StyleKind::Character => &mut self.character_styles,
            StyleKind::Object => &mut self.object_styles,
            StyleKind::Cell => &mut self.cell_styles,
            StyleKind::Table => &mut self.table_styles,
        }
    }

    /// Forgets the selections of documents `live` no longer lists.
    pub fn retain_docs(&mut self, live: &[DocKey]) {
        for list in [&mut self.paragraph_styles, &mut self.character_styles, &mut self.object_styles, &mut self.cell_styles, &mut self.table_styles] {
            list.retain_docs(live);
        }
        self.trap_presets.retain_docs(live);
        self.swatches.retain_docs(live);
        self.layers.retain_docs(live);
        self.layer_picks.retain(|doc, _| live.contains(doc));
    }

    /// `ui.inspect`'s `listSelections`: the rows of `doc` in pick order (style, trap preset and swatch names, layer ids) that the
    /// document still has, also while their panel is hidden. Layer rows count only while their pick holds
    /// ([`LayerPick::holds`]), as the Layers list shows them.
    pub fn report(&self, doc: Option<&designcraft_engine::DocState>) -> Value {
        let Some(st) = doc else {
            return json!({"paragraphStyles": [], "characterStyles": [], "objectStyles": [], "cellStyles": [], "tableStyles": [], "trapPresets": [], "swatches": [], "layers": []});
        };
        let (key, d) = ((st.uid, st.identity_epoch), &*st.doc);
        let over: Vec<u64> = st.selection.items.iter().map(|i| i.0).collect();
        let picks_hold = self.layer_picks.get(&key).is_none_or(|pick| pick.holds(&over, st.active_layer));
        let styles = |list: &ListSelection<StyleRow>, kind: StyleKind| -> Vec<String> {
            let has = |name: &str| kind.is_builtin(name) || d.styles.has(kind, name);
            list.keys_of(Some(key)).iter().filter_map(StyleRow::style).filter(|name| has(name)).map(str::to_owned).collect()
        };
        json!({
            "paragraphStyles": styles(&self.paragraph_styles, StyleKind::Paragraph),
            "characterStyles": styles(&self.character_styles, StyleKind::Character),
            "objectStyles": styles(&self.object_styles, StyleKind::Object),
            "cellStyles": styles(&self.cell_styles, StyleKind::Cell),
            "tableStyles": styles(&self.table_styles, StyleKind::Table),
            "trapPresets": self.trap_presets.keys_of(Some(key)).iter().filter(|name| trapping::is_builtin(name) || trapping::entry(d, name).is_some()).collect::<Vec<_>>(),
            "swatches": self.swatches.keys_of(Some(key)).iter().filter_map(RowKey::swatch).filter(|name| d.swatch(name).is_some()).collect::<Vec<_>>(),
            "layers": self.layers.keys_of(Some(key)).iter().filter(|id| picks_hold && d.layer(**id).is_some()).map(|id| id.0).collect::<Vec<_>>(),
        })
    }
}

/// A style renamed from its options dialog (`kind`: a style kind's id): a selected row stays selected.
pub fn style_renamed(app: &mut crate::DesignApp, kind: &str, from: &str, to: &str) {
    let Some(kind) = StyleKind::parse(kind) else { return };
    let Some(doc) = app.session.active().map(|st| (st.uid, st.identity_epoch)) else { return };
    current_renamed(app, kind, doc, from, to);
    app.ui.lists.styles(kind).of(doc).rename(&StyleRow::Style(from.to_owned()), StyleRow::Style(to.to_owned()));
}

/// The style a panel last showed as current follows its rename, so the panel doesn't take the new name for a new
/// current style and open the groups holding it.
fn current_renamed(app: &mut crate::DesignApp, kind: StyleKind, doc: (u64, u64), from: &str, to: &str) {
    if let Some(shown) = app.ui.style_current_shown.get_mut(&(kind, doc)).and_then(Option::as_mut).filter(|shown| shown.as_str() == from) {
        to.clone_into(shown);
    }
}

/// After a command that moved or renamed styles and groups of `kind` (`style.group`, `style.group.create`,
/// `style.group.rename`): every selected row follows its new name, and each moved group, with the groups inside it,
/// keeps whether the panel shows it open; a renamed current style is not taken for a new one. `result["renamed"]` maps
/// old style names to new ones; `groups` maps old group paths to new ones.
pub fn styles_moved(app: &mut crate::DesignApp, kind: StyleKind, result: &Value, groups: &[(String, String)]) {
    // A path's new place: by the longest moved group that is the path or holds it.
    let moved = |path: &str| {
        groups
            .iter()
            .filter_map(|(from, to)| {
                let rest = path.strip_prefix(from.as_str())?;
                (rest.is_empty() || rest.starts_with('/')).then(|| (from.len(), format!("{to}{rest}")))
            })
            .max_by_key(|(len, _)| *len)
            .map(|(_, new)| new)
    };
    let open = &mut app.ui.style_groups_open;
    let shifted: Vec<(String, String, bool)> = open
        .iter()
        .filter(|((k, _), _)| *k == kind)
        .filter_map(|((_, path), on)| moved(path.as_str()).filter(|new| new != path).map(|new| (path.clone(), new, *on)))
        .collect();
    for (old, _, _) in &shifted {
        open.remove(&(kind, old.clone()));
    }
    for (_, new, on) in shifted {
        open.insert((kind, new), on);
    }
    let Some(doc) = app.session.active().map(|st| (st.uid, st.identity_epoch)) else { return };
    let renamed: Vec<(&String, &str)> =
        result.get("renamed").and_then(Value::as_object).into_iter().flatten().filter_map(|(from, to)| Some((from, to.as_str()?))).collect();
    for (from, to) in &renamed {
        current_renamed(app, kind, doc, from, to);
    }
    let list = app.ui.lists.styles(kind).of(doc);
    for (from, to) in renamed {
        list.rename(&StyleRow::Style(from.clone()), StyleRow::Style(to.to_owned()));
    }
    for (from, to) in groups {
        list.rename(&StyleRow::Group(from.clone()), StyleRow::Group(to.clone()));
        // The groups inside a renamed or moved group move with it.
        let inner: Vec<(String, String)> = list
            .keys()
            .iter()
            .filter_map(|k| match k {
                StyleRow::Group(g) => {
                    g.strip_prefix(from.as_str()).filter(|rest| rest.starts_with('/')).map(|rest| (g.clone(), format!("{to}{rest}")))
                }
                StyleRow::Style(_) => None,
            })
            .collect();
        for (old, new) in inner {
            list.rename(&StyleRow::Group(old), StyleRow::Group(new));
        }
    }
}

/// Select-by-name for one list: armed by an Alt+Cmd press without Shift (Option+Cmd on macOS, Alt+Ctrl elsewhere) or the
/// context menu's "Select by Name"; while armed the list takes typed letters (type-ahead), so they reach no tool
/// shortcut. Kept between passes in the context's memory under the list's id ([`Self::load`], [`Self::keep`]).
#[derive(Clone, Debug, Default)]
pub struct NameSelect {
    armed: bool,
    list: Option<egui::Id>,
    lang: String,
    /// The press that armed the list is held: its passes change nothing until the pointer is up.
    holding: bool,
    /// Passes left before focus outside the list disarms it: arming moves the focus, which lands a pass later.
    settling: u8,
}

impl NameSelect {
    /// The state of `list`, with the interface language for its caption and announcement.
    pub fn load(ctx: &egui::Context, list: egui::Id, lang: &str) -> Self {
        let mut names: NameSelect = ctx.data(|d| d.get_temp(Self::memory(list))).unwrap_or_default();
        lang.clone_into(&mut names.lang);
        names
    }

    pub fn keep(self, ctx: &egui::Context) {
        if let Some(list) = self.list {
            ctx.data_mut(|d| d.insert_temp(Self::memory(list), self));
        }
    }

    fn memory(list: egui::Id) -> egui::Id {
        list.with("select-by-name")
    }

    /// Before showing the list: arms on an Alt+Cmd primary press without Shift inside `rect` (Shift+Alt+Cmd presses
    /// belong to the lists: options without applying); disarms on any other press there,
    /// on Escape and when focus has left the list. True while this pass's input must leave the selection alone (the
    /// arming press until release, an Escape that disarms): pass it to [`Self::after`].
    pub fn before(&mut self, ui: &egui::Ui, rect: egui::Rect, list: egui::Id) -> bool {
        let ctx = ui.ctx();
        if self.list != Some(list) {
            self.disarm(ctx);
            *self = NameSelect { list: Some(list), lang: std::mem::take(&mut self.lang), ..NameSelect::default() };
        }
        let (pressed, primary, at, mods, down, escape) = ui.input(|i| {
            (
                i.pointer.any_pressed(),
                i.pointer.primary_pressed(),
                i.pointer.interact_pos(),
                i.modifiers,
                i.pointer.any_down(),
                i.key_pressed(egui::Key::Escape),
            )
        });
        // A press on a popup over the list is not the list's.
        if pressed && at.is_some_and(|at| rect.contains(at) && ctx.layer_id_at(at) == Some(ui.layer_id())) {
            if primary && mods.alt && mods.command && !mods.shift {
                self.holding = true;
                self.arm(ctx, list);
                return true;
            }
            self.disarm(ctx);
        }
        // The runtime keeps Escape from egui's input for its own routing: its record of the pass's presses says.
        let escape = escape || !craft_ui_widgets::runtime::keys::escape_places(ctx).is_empty();
        if self.holding {
            self.holding = down;
            if escape {
                self.disarm(ctx);
            }
            return true;
        }
        if !self.armed {
            return false;
        }
        if escape && focus::has(ctx, list) {
            self.disarm(ctx);
            return true;
        }
        if self.settling > 0 {
            self.settling -= 1;
        } else if !focus::has(ctx, list) {
            self.disarm(ctx);
        }
        false
    }

    fn disarm(&mut self, ctx: &egui::Context) {
        if self.armed && self.list.is_some() && ctx.data(|d| d.get_temp::<egui::Id>(armed_memory())) == self.list {
            ctx.data_mut(|d| d.remove::<egui::Id>(armed_memory()));
        }
        self.armed = false;
    }

    /// Arms the list: the context menu's "Select by Name". Moves focus to the list and announces the caption.
    pub fn arm(&mut self, ctx: &egui::Context, list: egui::Id) {
        self.list = Some(list);
        self.armed = true;
        self.settling = 2;
        ctx.data_mut(|d| d.insert_temp(armed_memory(), list));
        focus::request(ctx, FocusTarget::Id(list));
        craft_ui_widgets::contract::announce(ctx, crate::i18n::tr(&self.lang, TYPE_A_NAME), Politeness::Polite);
    }

    pub fn armed(&self) -> bool {
        self.armed
    }

    /// After showing the list: when `held` (from [`Self::before`]) puts `selection` back as it was `before` and drops
    /// the pass's events, so the arming press or the Escape changes and applies nothing; then shows the caption while
    /// armed.
    pub fn after<K, E>(
        &mut self,
        ui: &mut egui::Ui,
        held: bool,
        before: Selection<K>,
        selection: &mut Selection<K>,
        events: &mut Vec<CollectionEvent<K, E>>,
    ) {
        if held {
            *selection = before;
            events.clear();
        }
        self.caption(ui);
    }

    /// The caption that shows while the list is armed, for a panel that places it itself.
    pub fn caption(&self, ui: &mut egui::Ui) {
        if self.armed {
            Text::new(crate::i18n::tr(&self.lang, TYPE_A_NAME).to_owned())
                .role(TypeRole::Caption)
                .shade(Shade::Muted)
                .sizing(Sizing::FillWidth)
                .show(ui);
        }
    }
}

fn armed_memory() -> egui::Id {
    egui::Id::unique("list_select::armed")
}

/// Whether an armed list holds the keyboard focus: typed letters and Escape are the list's, so the app's shortcuts
/// leave them (chords with Cmd or Ctrl still run).
pub fn naming(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<egui::Id>(armed_memory())).is_some_and(|list| focus::has(ctx, list))
}

/// Enter with several rows selected applies nothing: the status line's text, also announced.
pub fn select_one_to_apply(ctx: &egui::Context, lang: &str) -> String {
    let text = crate::i18n::tr(lang, SELECT_ONE_TO_APPLY);
    craft_ui_widgets::contract::announce(ctx, text, Politeness::Polite);
    text.to_owned()
}

/// The list settings every adopting panel uses: several rows, arrows select, type-ahead only while armed.
pub fn multi<'a, K: Clone + Eq + Hash + Send + Sync + 'static>(list: List<'a, K>, names: &NameSelect) -> List<'a, K> {
    list.select(SelectMode::Multi).arrows_select(true).type_ahead(names.armed())
}

/// Whether an activation applies (a plain click or Enter): false while Shift or Cmd is held, which only select.
pub fn applies(ctx: &egui::Context) -> bool {
    let mods = craft_ui_widgets::runtime::pointer::mods(ctx);
    !(mods.shift || mods.cmd)
}

/// The text-style rows' two Shift gestures that act although Shift is held (see [`style_gesture`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleGesture {
    /// Alt+Shift: apply the style and clear overrides.
    ClearOverrides,
    /// Cmd+Shift+Alt: apply nothing; a double click opens the style's options.
    OptionsOnly,
}

/// The gesture of an activation on a paragraph or character style row whose modifiers [`applies`] refuses, if any.
/// Either one makes the row the selection on its own: neither extends it.
pub fn style_gesture(ctx: &egui::Context) -> Option<StyleGesture> {
    let mods = craft_ui_widgets::runtime::pointer::mods(ctx);
    match (mods.alt && mods.shift, mods.cmd) {
        (true, false) => Some(StyleGesture::ClearOverrides),
        (true, true) => Some(StyleGesture::OptionsOnly),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_behavior::{SelectionChange, SelectionModel as _};

    const A: DocKey = (1, 0);
    const B: DocKey = (2, 0);

    /// Guards the per-document scope (a pick never carries over to another document), the prune on `settle`, and the
    /// pick order merges rely on (the first pick stays first through a range that contains it).
    #[test]
    fn selection_is_per_document_prunes_and_keeps_pick_order() {
        let mut list: ListSelection<&str> = ListSelection::default();
        list.of(A).bound().apply(SelectionChange::Toggle("c"));
        list.settle(|_| true);
        list.of(A).bound().apply(SelectionChange::Set(vec!["a", "b", "c"]));
        list.settle(|_| true);
        assert_eq!(list.first_picked(), Some(&"c"));
        assert_eq!(list.keys().len(), 3);

        assert!(list.of(B).is_empty());
        assert!(list.of(A).contains(&"a"), "the document's selection returns");

        list.settle(|key| *key != "a");
        assert!(!list.contains(&"a"));
        assert!(list.lead().is_some_and(|lead| list.contains(lead)), "a lead that left falls back to a remaining key");

        list.of(B).bound().apply(SelectionChange::Toggle("x"));
        list.settle(|_| true);
        assert!(list.of(A).contains(&"b"), "a pick in another document leaves this one's");
        assert!(list.of(B).contains(&"x"), "and each document keeps its own");

        // Closing the shown document forgets its picks and keeps the open one's.
        list.retain_docs(&[A]);
        assert!(list.keys_of(Some(B)).is_empty(), "a closed document's picks go");
        assert!(list.of(A).contains(&"b"), "an open document's picks stay");
    }
}
