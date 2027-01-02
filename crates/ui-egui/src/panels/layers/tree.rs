//! The document as the shared Layers panel reads it: the layers, and on each the current spread's objects.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use craft_keymap::Mods;
use craft_layers::ui::panel::MenuTarget;
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerProperties, LayerRowKey, LayerSelection, LayerTree, SubRowGroup, SubRows};
use craft_ui_widgets::contract::{Entry, PlainData, ReorderMove};
use craft_ui_widgets::style::DataColor;
use designcraft_doc::{Document, Item, ItemId, LayerId, SpreadRef};

use super::item_label;

/// A row of the panel: a layer, or an object on one (a group's members sit under the group).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
pub(crate) enum LayerKey {
    Layer(#[plain_data(assume = "a u64 newtype")] LayerId),
    Object(#[plain_data(assume = "a u64 newtype")] ItemId),
}

impl LayerKey {
    pub(super) fn is_layer(&self) -> bool {
        matches!(self, LayerKey::Layer(_))
    }

    pub(super) fn layer(self) -> Option<LayerId> {
        if let LayerKey::Layer(id) = self { Some(id) } else { None }
    }

    pub(super) fn object(self) -> Option<ItemId> {
        if let LayerKey::Object(id) = self { Some(id) } else { None }
    }
}

/// Nesting limit for listing group members.
const MAX_DEPTH: usize = 32;

/// One object of the spread and where its row hangs.
struct Node {
    item: Arc<Item>,
    layer: LayerId,
    parent: LayerKey,
}

/// The objects of one spread by id: `Document::item` searches the whole document.
#[derive(Default)]
struct SpreadIndex {
    nodes: HashMap<ItemId, Node>,
    /// The top-level objects of each layer, topmost first.
    tops: HashMap<LayerId, Vec<LayerKey>>,
}

impl SpreadIndex {
    fn of(doc: &Document, spread: SpreadRef) -> SpreadIndex {
        let mut index = SpreadIndex::default();
        for item in doc.spread(spread).iter().flat_map(|spread| spread.items.iter().rev()) {
            index.tops.entry(item.layer).or_default().push(LayerKey::Object(item.id));
            index.add(item, item.layer, LayerKey::Layer(item.layer), 1);
        }
        index
    }

    fn add(&mut self, item: &Arc<Item>, layer: LayerId, parent: LayerKey, depth: usize) {
        self.nodes.insert(item.id, Node { item: Arc::clone(item), layer, parent });
        if depth <= MAX_DEPTH {
            for child in members(item) {
                self.add(child, layer, LayerKey::Object(item.id), depth + 1);
            }
        }
    }
}

/// The members of a group the panel lists: a multi-state object is one row.
fn members(item: &Item) -> &[Arc<Item>] {
    if item.states.is_empty() { item.children() } else { &[] }
}

/// What the panel shows of the app; a new one is made only when a part of it changed.
#[derive(Clone, PlainData)]
pub(super) struct LayersModel {
    #[plain_data(assume = "a document behind its Arc never changes: an edit makes another")]
    pub(super) doc: Arc<Document>,
    #[plain_data(assume = "an index of plain numbers")]
    pub(super) spread: SpreadRef,
    #[plain_data(assume = "built from `doc` and never changed")]
    index: Arc<SpreadIndex>,
    #[plain_data(assume = "a u64 newtype")]
    pub(super) active: LayerId,
    /// The engine's object selection.
    #[plain_data(assume = "u64 newtypes")]
    pub(super) selected: Vec<ItemId>,
    /// The layer rows selected over the object selection.
    #[plain_data(assume = "u64 newtypes")]
    picked: Vec<LayerId>,
    /// The rows shown selected, the lead last.
    pub(super) rows: Vec<LayerKey>,
    /// The rows whose square is filled: the selected objects, the top-level objects and the layers that hold them.
    #[plain_data(assume = "built from `doc` and `selected` and never changed")]
    marked: Arc<HashSet<LayerKey>>,
    /// The layers and groups the user opened or closed. A layer nobody touched is open while it is the active one.
    pub(super) open: HashMap<LayerKey, bool>,
    /// What a row the export leaves out says to a screen reader, in the app's language.
    pub(super) nonprinting_word: String,
}

impl LayersModel {
    /// The model of `doc`, keeping what `last` read from the document while the document, the spread and the selection are
    /// the same.
    pub(super) fn new(
        last: Option<&LayersModel>,
        doc: Arc<Document>,
        spread: SpreadRef,
        active: LayerId,
        selected: Vec<ItemId>,
        picked: Vec<LayerId>,
        open: HashMap<LayerKey, bool>,
    ) -> LayersModel {
        let index = match last {
            Some(last) if Arc::ptr_eq(&last.doc, &doc) && last.spread == spread => Arc::clone(&last.index),
            _ => Arc::new(SpreadIndex::of(&doc, spread)),
        };
        let mut model = LayersModel {
            doc,
            spread,
            index,
            active,
            selected,
            picked,
            rows: Vec::new(),
            marked: Arc::default(),
            open,
            nonprinting_word: String::new(),
        };
        model.marked = match last {
            Some(last) if Arc::ptr_eq(&last.index, &model.index) && last.selected == model.selected => Arc::clone(&last.marked),
            _ => Arc::new(model.marks()),
        };
        model.rows = if model.picked.is_empty() { model.object_rows() } else { model.picked.iter().copied().map(LayerKey::Layer).collect() };
        model
    }

    /// The object that stands for `id` in the list: itself, or its top-level object when it has no row of its own (inside
    /// a multi-state object, or nested past [`MAX_DEPTH`]). `None` for an object on another spread.
    fn listed(&self, id: ItemId) -> Option<(ItemId, &Node)> {
        let find = |id: ItemId| self.index.nodes.get(&id).map(|node| (id, node));
        find(id).or_else(|| find(self.doc.top_level_of(id)?))
    }

    /// The rows the selected objects fill the squares of; of an object on another spread that is its layer's.
    fn marks(&self) -> HashSet<LayerKey> {
        let mut marks = HashSet::new();
        for id in &self.selected {
            if let Some((id, node)) = self.listed(*id) {
                marks.extend([LayerKey::Object(id), self.top_of(id), LayerKey::Layer(node.layer)]);
            } else if let Some(item) = self.doc.item(*id) {
                marks.insert(LayerKey::Layer(item.layer));
            }
        }
        marks
    }

    /// Whether this is the model [`new`](Self::new) would make of the same values.
    pub(super) fn shows(
        &self,
        doc: &Arc<Document>,
        spread: SpreadRef,
        active: LayerId,
        selected: &[ItemId],
        picked: &[LayerId],
        open: &HashMap<LayerKey, bool>,
    ) -> bool {
        Arc::ptr_eq(&self.doc, doc)
            && self.spread == spread
            && self.active == active
            && self.selected == selected
            && self.picked == picked
            && self.open == *open
    }

    /// The rows of the selected objects, the top-level object in place of one whose row is hidden or that has none; the
    /// active layer without any.
    fn object_rows(&self) -> Vec<LayerKey> {
        let mut rows = Vec::new();
        let mut listed = HashSet::new();
        for id in &self.selected {
            let Some((id, node)) = self.listed(*id).filter(|(_, node)| self.is_open(&LayerKey::Layer(node.layer))) else { continue };
            let own = LayerKey::Object(id);
            let row = if node.parent.is_layer() || self.ancestors(own).all(|row| self.is_open(&row)) { own } else { self.top_of(id) };
            if listed.insert(row) {
                rows.push(row);
            }
        }
        if rows.is_empty() {
            rows.push(LayerKey::Layer(self.active));
        }
        rows
    }

    /// The groups `row` is in, innermost first, then its layer.
    fn ancestors(&self, row: LayerKey) -> impl Iterator<Item = LayerKey> + '_ {
        std::iter::successors(self.parent(&row), |row| self.parent(row))
    }

    fn top_of(&self, id: ItemId) -> LayerKey {
        self.ancestors(LayerKey::Object(id)).filter(|row| !row.is_layer()).last().unwrap_or(LayerKey::Object(id))
    }

    /// The top-level objects of the selection, for a move to another layer: a group's members move with their group.
    pub(super) fn selected_tops(&self) -> Vec<ItemId> {
        let mut tops: Vec<ItemId> = Vec::new();
        for id in self.selected.iter().filter_map(|id| self.doc.top_level_of(*id)) {
            if !tops.contains(&id) {
                tops.push(id);
            }
        }
        tops
    }

    /// The layer a row is or lies on.
    pub(super) fn layer_of(&self, row: LayerKey) -> Option<LayerId> {
        match row {
            LayerKey::Layer(id) => Some(id),
            LayerKey::Object(id) => Some(self.index.nodes.get(&id)?.layer),
        }
    }

    /// Whether drops may land on `layer`: a locked or hidden one takes them only with Cmd/Ctrl.
    pub(super) fn takes(&self, layer: LayerId, mods: Mods) -> bool {
        self.doc.layer(layer).is_some_and(|layer| mods.cmd || (layer.visible && !layer.locked))
    }

    /// Whether the export leaves the row out: a nonprinting layer or object, or anything inside one.
    fn nonprinting(&self, row: LayerKey) -> bool {
        let marked = |row: LayerKey| match row {
            LayerKey::Layer(id) => self.doc.layer(id).is_some_and(|layer| !layer.printable),
            LayerKey::Object(id) => self.index.nodes.get(&id).is_some_and(|node| node.item.nonprinting),
        };
        marked(row) || self.ancestors(row).any(marked)
    }

    /// Every row that can open.
    pub(super) fn groups(&self) -> impl Iterator<Item = LayerKey> + '_ {
        let groups = self.index.nodes.iter().filter(|(_, node)| !members(&node.item).is_empty()).map(|(id, _)| LayerKey::Object(*id));
        self.doc.layers.iter().map(|layer| LayerKey::Layer(layer.id)).chain(groups)
    }

    pub(super) fn is_marked(&self, row: LayerKey) -> bool {
        self.marked.contains(&row)
    }
}

impl LayerTree for LayersModel {
    type Id = LayerKey;

    fn children(&self, parent: Option<&LayerKey>) -> Vec<LayerKey> {
        match parent {
            None => self.doc.layers.iter().map(|layer| LayerKey::Layer(layer.id)).collect(),
            Some(LayerKey::Layer(id)) => self.index.tops.get(id).cloned().unwrap_or_default(),
            Some(LayerKey::Object(id)) => {
                let nodes = &self.index.nodes;
                let items = nodes.get(id).into_iter().flat_map(|node| members(&node.item).iter().rev());
                items.filter(|item| nodes.contains_key(&item.id)).map(|item| LayerKey::Object(item.id)).collect()
            }
        }
    }

    fn parent(&self, row: &LayerKey) -> Option<LayerKey> {
        Some(self.index.nodes.get(&row.object()?)?.parent)
    }

    fn is_open(&self, row: &LayerKey) -> bool {
        self.open.get(row).copied().unwrap_or(*row == LayerKey::Layer(self.active))
    }

    fn sub_rows_open(&self, _: &LayerKey, _: SubRowGroup) -> bool {
        false
    }

    fn sub_rows(&self, _: &LayerKey, _: SubRowGroup) -> Option<SubRows> {
        None
    }

    fn info(&self, row: &LayerKey) -> LayerInfo {
        let layer = self.layer_of(*row).and_then(|id| self.doc.layer(id));
        let color = layer.map(|layer| DataColor::new(super::c32(layer.color)));
        let mut info = match row {
            LayerKey::Layer(_) => {
                let mut info = LayerInfo::new(layer.map(|layer| layer.name.clone()).unwrap_or_default(), LayerKind::Layer);
                info.visible = layer.is_some_and(|layer| layer.visible);
                info.locks.all = layer.is_some_and(|layer| layer.locked);
                info.renamable = false;
                info
            }
            LayerKey::Object(id) => {
                let Some(node) = self.index.nodes.get(id) else { return LayerInfo::new("", LayerKind::Object) };
                let mut info = LayerInfo::new(item_label(&self.doc, &node.item), LayerKind::Object);
                info.visible = !node.item.hidden;
                info.locks.all = node.item.locked;
                let hidden = |row: LayerKey| row.object().and_then(|id| self.index.nodes.get(&id)).is_some_and(|node| node.item.hidden);
                info.dimmed = node.item.hidden || !layer.is_some_and(|layer| layer.visible) || self.ancestors(*row).any(hidden);
                // An unnamed object shows its automatic label in brackets and goes back to it with an empty name.
                info.rename_draft = node.item.name.is_empty().then(|| info.name.trim_start_matches('<').trim_end_matches('>').to_owned());
                info.name_optional = true;
                info
            }
        };
        info.color = color;
        if self.nonprinting(*row) {
            info.italic = true;
            info.description = Some(self.nonprinting_word.clone());
        }
        info
    }

    /// A layer's colour is set in Layer Options.
    fn label_colors_in_menu(&self, _: &MenuTarget<LayerKey>) -> bool {
        false
    }

    fn selection(&self) -> LayerSelection<LayerKey> {
        LayerSelection::new(self.rows.clone(), self.rows.last().copied(), LayerPart::Pixels)
    }

    fn properties(&self) -> Option<LayerProperties> {
        None
    }

    fn blend_modes(&self, _: bool, _: &str) -> Vec<Entry<String>> {
        Vec::new()
    }

    fn top_level_takes(&self, rows: &[LayerRowKey<LayerKey>]) -> bool {
        rows.iter().all(|row| row.layer().is_layer())
    }

    fn top_level_only(&self, rows: &[LayerRowKey<LayerKey>]) -> bool {
        self.top_level_takes(rows)
    }

    /// Selected layers move together, and so do selected objects. A row shown selected for an object inside it
    /// ([`object_rows`](LayersModel::object_rows)) stays, and moves alone when it is the one grabbed.
    fn drags_with(&self, grabbed: &LayerKey, row: &LayerKey) -> bool {
        let selected = |row: &LayerKey| row.object().is_some_and(|id| self.selected.contains(&id));
        (grabbed.is_layer() && row.is_layer()) || (selected(grabbed) && selected(row))
    }

    /// Layers move among layers; objects within their group, or to a layer.
    fn accepts_drop(&self, mv: &ReorderMove<LayerRowKey<LayerKey>>, mods: Mods) -> bool {
        let into = mv.parent.as_ref().map(|row| *row.layer());
        let from = mv.keys.first().and_then(|row| self.parent(row.layer()));
        // `object.reorder` moves objects of one parent.
        mv.keys.iter().all(|row| self.parent(row.layer()) == from)
            && match into {
                None => self.top_level_takes(&mv.keys),
                Some(into) => {
                    from.is_some() && (into.is_layer() || from == Some(into)) && self.layer_of(into).is_some_and(|layer| self.takes(layer, mods))
                }
            }
    }
}
