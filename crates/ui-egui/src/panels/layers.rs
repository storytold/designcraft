//! Layers panel: expandable layer rows listing the current spread's objects topmost first
//! (`<rectangle>`, `<first words…>` for text frames; groups expand to their members), with eye /
//! lock columns per layer and per object and a selection square in the layer colour. Drag a
//! layer row to reorder layers, an object or group row to restack it, move it to another layer,
//! nest it inside an ordinary group or move it out to a parent group or layer, and a filled
//! selection square onto another layer to move the selection there. A selected row drags the
//! selected objects that share its parent (for a top-level row, those on its layer). Locked and
//! hidden layers take drops only with Cmd/Ctrl held.
//!
//! The panel is one framework `List` (see `framework`): the rows, drops, rename in place and menu run the engine commands
//! below.

use designcraft_doc::{Content, Document, Item, ItemId, ItemLoc, LayerId, SpreadRef};
use egui::{Color32, Ui};
use serde_json::json;

use crate::DesignApp;

/// Display name of an item: its own name, the first words of a text frame's story, the file a
/// graphic frame shows (as InDesign lists placed images), or the kind.
pub fn item_label(doc: &Document, it: &Item) -> String {
    if !it.name.is_empty() {
        return it.name.clone();
    }
    if let Content::Text(tf) = &it.content
        && let Some(story) = doc.story(tf.story)
        && let Some(words) = first_words(&story.text, LABEL_CHARS)
    {
        return format!("<{words}>");
    }
    if let Some(name) = it.graphic().and_then(|g| doc.assets.get(&g.asset)).map(|a| a.name.trim()).filter(|n| !n.is_empty()) {
        return format!("<{name}>");
    }
    it.default_label().to_string()
}

/// Characters of a story a text frame's label shows.
const LABEL_CHARS: usize = 24;

/// The first whole words of `text` that fit in `max` characters (the first word cut to `max` when
/// it alone is longer), with "…" when more text follows; `None` when the text has no words.
/// Control characters and private-use characters (markers) separate words like spaces. Reads
/// only as far as the label needs, plus any run of separators after it, so a long story costs no
/// more than a short one.
fn first_words(text: &str, max: usize) -> Option<String> {
    let sep = |c: char| c.is_whitespace() || c.is_control() || ('\u{E000}'..='\u{F8FF}').contains(&c);
    let mut chars = text.chars().peekable();
    let mut out = String::new();
    let mut len = 0;
    loop {
        while chars.next_if(|c| sep(*c)).is_some() {}
        if chars.peek().is_none() {
            return (len > 0).then_some(out);
        }
        // The room this word has: after a space, unless it is the first.
        let room = if len == 0 { max } else { max.saturating_sub(len + 1) };
        let mut word = String::new();
        let mut n = 0;
        while n <= room
            && let Some(c) = chars.next_if(|c| !sep(*c))
        {
            word.push(c);
            n += 1;
        }
        if n > room {
            // Too long for what is left: a first word is cut, a later one dropped.
            if len == 0 {
                out = word.chars().take(max).collect();
            }
            out.push('…');
            return Some(out);
        }
        if len > 0 {
            out.push(' ');
            len += 1;
        }
        out.push_str(&word);
        len += n;
    }
}

fn c32(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// What a drag in the Layers panel carries.
#[derive(Clone, Debug, PartialEq)]
enum LayersDrag {
    Layer(LayerId),
    /// Objects that share one parent: the spread (`group: None`) or a group.
    Objects {
        ids: Vec<ItemId>,
        group: Option<ItemId>,
    },
    /// The selected objects, from a layer's selection square.
    Selection,
}

/// Where a drag would land.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DropAt {
    /// The layer slot at this index of `doc.layers` (0 = top).
    LayerSlot(usize),
    /// Onto a layer: to the top of its stack.
    OntoLayer(LayerId),
    /// Onto a group: to the top of its stack.
    OntoGroup(ItemId),
    /// In front of (`above`) or behind an object.
    Object { id: ItemId, above: bool },
}

/// The command a drop runs.
fn drop_command(drag: &LayersDrag, at: DropAt, doc: &Document, selected: &[ItemId]) -> Option<(&'static str, serde_json::Value)> {
    let ids = |ids: &[ItemId]| ids.iter().map(|i| i.0).collect::<Vec<_>>();
    match (drag, at) {
        (LayersDrag::Layer(id), DropAt::LayerSlot(slot)) => {
            let from = doc.layers.iter().position(|l| l.id == *id)?;
            let to = if slot > from { slot - 1 } else { slot };
            Some(("layer.move", json!({"id": id.0, "to": to})))
        }
        (LayersDrag::Selection, DropAt::OntoLayer(l)) => {
            // Group members move with their group.
            let mut tops: Vec<ItemId> = Vec::new();
            for t in selected.iter().filter_map(|i| doc.top_level_of(*i)) {
                if !tops.contains(&t) {
                    tops.push(t);
                }
            }
            let moves = tops.iter().any(|i| doc.item(*i).is_some_and(|it| it.layer != l));
            moves.then(|| ("object.setLayer", json!({"layer": l.0, "ids": ids(&tops)})))
        }
        (LayersDrag::Objects { ids: o, group }, DropAt::OntoLayer(l)) => {
            let mut params = json!({"ids": ids(o), "layer": l.0, "index": 0});
            if group.is_some() {
                params["extract"] = true.into();
            }
            Some(("object.reorder", params))
        }
        (LayersDrag::Objects { ids: o, .. }, DropAt::OntoGroup(g)) => Some(("object.reorder", json!({"ids": ids(o), "group": g.0, "index": 0}))),
        (LayersDrag::Objects { ids: o, group }, DropAt::Object { id, above }) => {
            let target_group = doc.find(id).and_then(|loc| {
                let (_, parent) = loc.path.split_last()?;
                (!parent.is_empty()).then(|| doc.item_at(&ItemLoc { spread: loc.spread, path: parent.to_vec() }).map(|it| it.id)).flatten()
            });
            let mut params = json!({"ids": ids(o), if above { "above" } else { "below" }: id.0});
            if target_group != *group {
                match target_group {
                    None => params["extract"] = true.into(),
                    Some(g) => params["group"] = g.0.into(),
                }
            }
            Some(("object.reorder", params))
        }
        _ => None,
    }
}

/// Nesting limit for listing group members (matches engine `MAX_GROUP_DEPTH`).
const MAX_DEPTH: usize = 64;

/// The panel: one framework `List` of layer rows and the object rows under them, with the footer bar and the layer menu.
pub fn show(app: &mut DesignApp, ui: &mut Ui) {
    framework::show(app, ui);
}

/// The panel on the craft UI framework: one tree `List` of layer rows and the object rows under them, the footer bar and
/// the layer menu, all framework components. It runs the engine commands in `drop_command` and below.
mod framework {
    use std::borrow::Cow;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::sync::Arc;

    use craft_behavior::{ColumnKey, ColumnWidth, DisplayOrder, EditEvent, ItemSource, Metrics, PressPhase, Selection, SelectionChange, Sense};
    use craft_ui_panels::sections::{FooterAction, FooterBar};
    use craft_ui_widgets::contract::{
        Bind, CollectionEvent, ColumnSpec, Common, Component, Cx, DragPreview, DropAt as PlaceAt, DropKind, DropPlace, ListDrag, MeasureCx, PaintUi,
        Pointer as _, Props as _, ReorderMove, ReorderRule, Role, Show as _, ShowCollection as _, ShowContainer as _, Sizing, ToggleColumn,
    };
    use craft_ui_widgets::display::{Divider, Shade, Text};
    use craft_ui_widgets::list::{List, ListRow, RowEvent, RowInk, ToggleCell};
    use craft_ui_widgets::menu::{Menu, MenuItem};
    use craft_ui_widgets::primitives::{ContentPainterCx, IconSpec, PaintShape, StrokeWidth};
    use craft_ui_widgets::runtime::{drag::drop_modifiers, env::Label};
    use craft_ui_widgets::style::{ComponentStyle, DataColor, FocusLook, StyleCx, TypeRole};
    use egui::{Color32, CornerRadius, Rect, Response, Ui, Vec2, vec2};
    use serde_json::{Value, json};

    use super::{Document, DropAt, Item, ItemId, LayerId, LayersDrag, MAX_DEPTH, SpreadRef, c32, drop_command, item_label};
    use crate::DesignApp;
    use crate::list_select::{self, ListSelection, NameSelect};

    const EYE: ColumnKey = ColumnKey::new("eye");
    const LOCK: ColumnKey = ColumnKey::new("lock");
    const NAME: ColumnKey = ColumnKey::new("name");

    type Command = (&'static str, Value);
    type Event = CollectionEvent<LayerKey, RowEvent>;

    /// A row of the tree: a layer, or an object on one (a group's members sit under the group).
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub(super) enum LayerKey {
        Layer(LayerId),
        Object(ItemId),
    }

    /// What a drag of a layer row carries for the footer's Create New Layer, which duplicates the layer.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct DragLayer(pub(super) LayerId);

    /// What a drag of a filled selection square carries: the selection, for the layer rows to take.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct DragSelection;

    /// What the panel keeps between passes.
    #[derive(Clone, Default)]
    pub(super) struct Memory {
        /// The layers and groups the user opened or closed. A layer nobody touched is open while it is the active one.
        open: HashMap<LayerKey, bool>,
        /// The rows the last pass revealed, so a selection scrolls into view once.
        revealed: Vec<u64>,
        /// The row keyboard navigation moves from.
        lead: Option<LayerKey>,
        /// What the last menu request was for.
        menu: Option<MenuFor>,
        /// Where the list was last shown: an Alt+Cmd press there arms select-by-name.
        list_rect: Option<Rect>,
        /// Raw insertion gap from the last accepted pointer reorder, for deferred delivery.
        pointer_insert: Option<(MoveSig, usize)>,
    }

    /// Key fields of a `ReorderMove`, used to match a saved raw insertion gap.
    #[derive(Clone, PartialEq, Eq)]
    struct MoveSig {
        key: LayerKey,
        keys: Vec<LayerKey>,
        to: usize,
        parent: Option<LayerKey>,
    }

    fn move_sig(mv: &ReorderMove<LayerKey>) -> MoveSig {
        MoveSig { key: mv.key, keys: mv.keys.clone(), to: mv.to, parent: mv.parent }
    }

    /// What a menu of the list is for.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum MenuFor {
        Layer(LayerId),
        /// An object row: only Select by Name.
        Object,
        /// The list's empty space: only Select by Name.
        Empty,
    }

    impl Memory {
        fn is_open(&self, key: &LayerKey, active: LayerId) -> bool {
            self.open.get(key).copied().unwrap_or(*key == LayerKey::Layer(active))
        }
    }

    /// One displayed row.
    struct Line {
        key: LayerKey,
        layer: LayerId,
        /// The group the object sits in; `None` for a layer and for an object at the top level of its layer.
        group: Option<ItemId>,
        depth: usize,
        has_children: bool,
        /// Whether a dragged object or group can be dropped onto this row's center to land inside it.
        can_nest: bool,
        open: bool,
        label: String,
        /// The eye cell: the layer is shown, the object is not hidden.
        on: bool,
        locked: bool,
        /// The row is on a hidden layer, or is hidden itself.
        dim: bool,
        color: Color32,
    }

    /// The rows of the tree in display order: layers top to bottom, and under each open layer its objects topmost first.
    struct Lines {
        rows: Vec<Line>,
        index: HashMap<LayerKey, usize>,
    }

    /// What the walk down one layer's objects needs.
    struct Walk<'a> {
        doc: &'a Document,
        memory: &'a Memory,
        active: LayerId,
        layer: LayerId,
        dim: bool,
        color: Color32,
    }

    impl Lines {
        fn build(doc: &Document, spread: &designcraft_doc::ItemList, memory: &Memory, active: LayerId) -> Lines {
            let mut rows = Vec::new();
            for l in &doc.layers {
                let key = LayerKey::Layer(l.id);
                let open = memory.is_open(&key, active);
                let color = c32(l.color);
                rows.push(Line {
                    key,
                    layer: l.id,
                    group: None,
                    depth: 0,
                    has_children: true,
                    can_nest: true,
                    open,
                    label: l.name.clone(),
                    on: l.visible,
                    locked: l.locked,
                    dim: false,
                    color,
                });
                if open {
                    let items: Vec<Arc<Item>> = spread.iter().filter(|i| i.layer == l.id).cloned().collect();
                    let walk = Walk { doc, memory, active, layer: l.id, dim: !l.visible, color };
                    walk.push_objects(&mut rows, &items, None, 1, false);
                }
            }
            let index = rows.iter().enumerate().map(|(at, row)| (row.key, at)).collect();
            Lines { rows, index }
        }

        fn line(&self, key: &LayerKey) -> Option<&Line> {
            self.index.get(key).and_then(|at| self.rows.get(*at))
        }
    }

    impl Walk<'_> {
        /// The rows of `items` (back to front) topmost first, each group's members under it while it is open.
        fn push_objects(&self, rows: &mut Vec<Line>, items: &[Arc<Item>], group: Option<ItemId>, depth: usize, locked_ancestor: bool) {
            for it in items.iter().rev() {
                let key = LayerKey::Object(it.id);
                let expandable = !it.children().is_empty() && it.states.is_empty() && depth < MAX_DEPTH;
                let locked_chain = locked_ancestor || it.locked;
                let can_nest = it.is_group() && it.states.is_empty() && it.flex.is_none() && !locked_chain && depth < MAX_DEPTH;
                let open = expandable && self.memory.is_open(&key, self.active);
                rows.push(Line {
                    key,
                    layer: self.layer,
                    group,
                    depth,
                    has_children: expandable,
                    can_nest,
                    open,
                    label: item_label(self.doc, it),
                    on: !it.hidden,
                    locked: it.locked,
                    dim: self.dim || it.hidden,
                    color: self.color,
                });
                if open {
                    self.push_objects(rows, it.children(), Some(it.id), depth + 1, locked_chain);
                }
            }
        }
    }

    impl DisplayOrder<LayerKey> for Lines {
        fn len(&self) -> usize {
            self.rows.len()
        }

        fn key(&self, at: usize) -> LayerKey {
            self.rows[at].key
        }

        fn index_of(&self, key: &LayerKey) -> Option<usize> {
            self.index.get(key).copied()
        }

        fn depth(&self, at: usize) -> usize {
            self.rows[at].depth
        }

        fn has_children(&self, at: usize) -> bool {
            self.rows[at].has_children
        }

        fn allows_center_drop(&self, at: usize) -> bool {
            self.rows[at].can_nest
        }

        fn open(&self, at: usize) -> bool {
            self.rows[at].open
        }

        fn text(&self, at: usize) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self.rows[at].label.as_str()))
        }
    }

    impl ItemSource<LayerKey> for Lines {
        fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
            let row = &self.rows[at];
            if *column == EYE { row.on } else { row.locked }
        }
    }

    /// The panel's words in the app's language, and what its rows hand back.
    struct Words {
        hide: String,
        show: String,
        lock: String,
        unlock: String,
        select: String,
        select_drag: String,
        badge: String,
        active: String,
    }

    impl Words {
        fn of(language: &str) -> Words {
            let tr = |text: &str| crate::i18n::tr(language, text).to_owned();
            Words {
                hide: tr("Hide"),
                show: tr("Show"),
                lock: tr("Lock"),
                unlock: tr("Unlock"),
                select: tr("Select"),
                select_drag: tr("Select; drag to move the selection to another layer"),
                badge: tr("Move Selection Here"),
                active: tr("Active Layer"),
            }
        }
    }

    /// What the app holds about the document the panel shows.
    struct Panel {
        doc: Arc<Document>,
        identity: (u64, u64),
        active: LayerId,
        selected: Vec<ItemId>,
        language: String,
        location: String,
        spread: designcraft_doc::ItemList,
    }

    impl Panel {
        fn of(app: &DesignApp) -> Option<Panel> {
            let st = app.session.active()?;
            let doc = st.doc.clone();
            let fallback = if st.editing_parents { SpreadRef::Parent(0) } else { SpreadRef::Doc(0) };
            let (spread_ref, page_in_spread) = crate::canvas::current_spread_page(app).unwrap_or((fallback, 0));
            let current = doc.spread(spread_ref);
            let location = match spread_ref {
                SpreadRef::Doc(si) => {
                    let page = app.session.page_label(doc.first_page_of_spread(si) + page_in_spread);
                    format!("{}: {page}", crate::i18n::tr(&app.ui.language, "Page"))
                }
                SpreadRef::Parent(_) => current.and_then(|sp| sp.parent.as_ref()).map(|parent| parent.label()).unwrap_or_default(),
            };
            let spread = current.map(|sp| sp.items.clone()).unwrap_or_default();
            Some(Panel {
                identity: (st.uid, st.identity_epoch),
                active: st.active_layer,
                selected: st.selection.items.clone(),
                language: app.ui.language.clone(),
                location,
                spread,
                doc,
            })
        }

        fn selected_ids(&self) -> Vec<u64> {
            self.selected.iter().map(|i| i.0).collect()
        }

        /// The top-level objects of the selection: an object selected inside a closed group shows as its group.
        fn shown(&self) -> Vec<ItemId> {
            self.selected.iter().map(|i| self.doc.top_level_of(*i).unwrap_or(*i)).collect()
        }

        fn layer_closed(&self, layer: LayerId) -> bool {
            self.doc.layer(layer).is_some_and(|l| l.locked || !l.visible)
        }
    }

    /// The first row a new selection reveals, and the layers it opens: once per selection, so the panel can still be
    /// scrolled and closed freely afterwards.
    fn reveal_selection(panel: &Panel, memory: &mut Memory) -> bool {
        let now: Vec<u64> = panel.shown().iter().map(|i| i.0).collect();
        let reveal = !now.is_empty() && memory.revealed != now;
        memory.revealed = now;
        if reveal {
            for layer in panel.selected.iter().filter_map(|i| panel.doc.item(*i).map(|it| it.layer)) {
                let key = LayerKey::Layer(layer);
                if !memory.is_open(&key, panel.active) {
                    memory.open.insert(key, true);
                }
            }
        }
        reveal
    }

    /// The selected objects that have rows, using their top-level group only for a hidden child. Selecting both a visible
    /// child and its ancestor would make the tree's drag move the ancestor with it.
    fn list_selection(panel: &Panel, lines: &Lines, lead: Option<LayerKey>) -> Selection<LayerKey> {
        let mut items: Vec<LayerKey> = Vec::new();
        for id in &panel.selected {
            let own = LayerKey::Object(*id);
            let key = if lines.index.contains_key(&own) { own } else { LayerKey::Object(panel.doc.top_level_of(*id).unwrap_or(*id)) };
            if lines.index.contains_key(&key) && !items.contains(&key) {
                items.push(key);
            }
        }
        if items.is_empty() {
            items.push(LayerKey::Layer(panel.active));
        }
        let lead = lead.filter(|key| items.contains(key)).or_else(|| items.first().copied());
        Selection::new(items, lead, lead)
    }

    /// The rows the list shows selected: the layer rows picked over the current object selection, else the objects.
    fn shown_selection(panel: &Panel, lines: &Lines, picked: &mut ListSelection<LayerId>, lead: Option<LayerKey>) -> Selection<LayerKey> {
        if picked.is_empty() {
            return list_selection(panel, lines, lead);
        }
        let layers = picked.bound();
        let key = |id: &LayerId| LayerKey::Layer(*id);
        Selection::new(layers.items.iter().map(key).collect(), layers.lead.as_ref().map(key), layers.anchor.as_ref().map(key))
    }

    fn is_layer(key: &LayerKey) -> bool {
        matches!(key, LayerKey::Layer(_))
    }

    /// What a change of the list's selection leaves selected, kept to one kind of row, and the command it runs. A toggle
    /// of the other kind starts a selection of that row alone; otherwise, with both kinds present, the lead's kind wins.
    /// Layer rows activate the lead's layer and leave the object selection alone; object rows select their objects.
    fn one_kind(
        before: &Selection<LayerKey>,
        after: &Selection<LayerKey>,
        change: &SelectionChange<LayerKey>,
    ) -> (Selection<LayerKey>, Option<Command>) {
        let objects = |keys: &[LayerKey]| -> Vec<u64> {
            keys.iter()
                .filter_map(|key| match key {
                    LayerKey::Object(id) => Some(id.0),
                    LayerKey::Layer(_) => None,
                })
                .collect()
        };
        let kept = match change {
            SelectionChange::Toggle(key) if after.contains(key) && before.items.iter().any(|other| is_layer(other) != is_layer(key)) => {
                Selection::single(*key)
            }
            _ => {
                let lead = after.lead.filter(|lead| after.contains(lead)).or_else(|| after.items.last().copied());
                let Some(layers) = lead.map(|lead| is_layer(&lead)).or_else(|| match change {
                    SelectionChange::Toggle(key) => Some(is_layer(key)),
                    _ => None,
                }) else {
                    return (Selection::default(), None);
                };
                let items: Vec<LayerKey> = after.items.iter().copied().filter(|key| is_layer(key) == layers).collect();
                let anchor = after.anchor.filter(|anchor| items.contains(anchor)).or_else(|| items.first().copied());
                Selection::new(items, lead, anchor)
            }
        };
        let command = match (kept.lead, change) {
            (Some(LayerKey::Layer(id)), _) => Some(("layer.activate", json!({"id": id.0}))),
            (_, SelectionChange::Toggle(LayerKey::Object(id))) if before.items.iter().all(|key| !is_layer(key)) => {
                Some(("selection.toggle", json!({"id": id.0})))
            }
            (Some(LayerKey::Object(_)), _) => Some(("selection.set", json!({"ids": objects(&kept.items)}))),
            (None, _) => None,
        };
        (kept, command)
    }

    // ---------------------------------------------------------------------------------------------------------------
    // The selection square

    /// The look of the selection square.
    #[derive(Clone, Debug, PartialEq)]
    struct SelectionSquareStyle {
        focus: FocusLook,
        /// The cell the square sits in, which a press on it takes.
        cell: f32,
        /// The square itself.
        mark: f32,
    }

    impl ComponentStyle for SelectionSquareStyle {
        fn focus(&self) -> Option<&FocusLook> {
            Some(&self.focus)
        }

        fn metrics(&self) -> Metrics {
            Metrics::new()
        }
    }

    /// The square at the end of a row, in the layer's colour: filled while the layer's objects (or the object) are
    /// selected, outlined under the pointer otherwise. A click selects; a filled one on a layer row also drags the
    /// selection to another layer.
    #[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
    struct SelectionSquare {
        #[common]
        common: Common,
        color: Color32,
        on: bool,
        /// The badge a drag from the square shows; the square drags only when it has one.
        drag: Option<Label>,
    }

    impl SelectionSquare {
        fn new(name: String, color: Color32, on: bool, drag: Option<Label>) -> Self {
            SelectionSquare { common: Common::new(), color, on, drag }.label(name)
        }
    }

    impl Component for SelectionSquare {
        const ROLE: Role = Role::BUTTON;
        const PARTS: bool = false;
        const SHOWS_LABEL: bool = false;
        const OVERLAYS: bool = false;
        type Style = SelectionSquareStyle;
        type Output = Response;

        fn style(cx: &StyleCx<'_>, _: SelectionSquareStyleKey) -> SelectionSquareStyle {
            SelectionSquareStyle { focus: cx.focus_look(), cell: cx.tokens.size.icon.sm, mark: cx.tokens.size.icon.glyph_sm }
        }

        fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
            Vec2::splat(cx.style.cell)
        }

        fn sense(&self) -> Sense {
            if self.drag.is_some() { Sense::CLICK | Sense::DRAG | Sense::FOCUS } else { Sense::CLICK | Sense::FOCUS }
        }

        fn update(&mut self, cx: &mut Cx<'_, Self>) {
            cx.join_roving();
            if let Some(badge) = &self.drag
                && matches!(cx.press().phase, PressPhase::DragStart { .. })
            {
                cx.start_drag(DragSelection, DragPreview::Badge(badge.clone()));
            }
        }

        fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
            let mark = Rect::from_center_size(cx.rect.center(), Vec2::splat(cx.style.mark));
            let shape = PaintShape::Rect(mark, CornerRadius::ZERO);
            let draw = ui.draw();
            if self.on {
                draw.data_fill(&shape, DataColor::new(self.color));
            } else if cx.hit() {
                draw.stroke(&shape, StrokeWidth::Thin, DataColor::new(self.color));
            }
        }

        fn finish(self, cx: Cx<'_, Self>) -> Response {
            cx.response.clone()
        }
    }

    // ---------------------------------------------------------------------------------------------------------------
    // The rows

    /// What a row shows besides its line.
    #[derive(Clone, Copy)]
    struct Facts {
        /// A layer row of the active layer.
        active: bool,
        /// The square is filled: the layer holds selected objects, the object is selected.
        square_on: bool,
        /// The active layer while objects hold the selection.
        highlight: bool,
    }

    /// The row of `line`; the list adds its cells and state.
    fn row_of<'r>(line: &Line, facts: Facts, words: &'r Words, squares: &'r RefCell<Vec<LayerKey>>) -> ListRow<'r> {
        let is_layer = matches!(line.key, LayerKey::Layer(_));
        let eye_tip = if line.on { &words.hide } else { &words.show };
        let lock_tip = if line.locked { &words.unlock } else { &words.lock };
        let mut row = ListRow::new(line.label.clone())
            .layer(true)
            .strong(is_layer)
            .depth(line.depth)
            .highlight(facts.highlight)
            .toggle(ToggleCell::eye(EYE, line.on).empty_off().tooltip(eye_tip.clone()))
            .toggle(ToggleCell::lock(LOCK, line.locked).empty_off().tooltip(lock_tip.clone()));
        if line.has_children {
            row = row.group(line.open);
        }
        if line.dim {
            row = row.ink(RowInk::Dimmed);
        }
        if is_layer {
            let color = DataColor::new(line.color);
            row = row.lead_painter(move |cx: &ContentPainterCx<'_>, slot: Rect| {
                let chip = Rect::from_center_size(slot.center(), vec2(cx.stroke_width(StrokeWidth::Heavy), slot.width()));
                cx.with_draw(|draw| draw.data_fill(&PaintShape::Rect(chip, CornerRadius::ZERO), color));
            });
        }
        let drags = is_layer && facts.square_on;
        let hint = if drags { &words.select_drag } else { &words.select };
        let square =
            SelectionSquare::new(hint.clone(), line.color, facts.square_on, drags.then(|| Label::from(words.badge.clone()))).tooltip(hint.clone());
        let key = line.key;
        row = row.trailing_field(square, move |response: Response| {
            if craft_ui_widgets::contract::clicked(&response) {
                squares.borrow_mut().push(key);
            }
        });
        if facts.active {
            row = row.trailing_icon(IconSpec::svg(crate::icons::id("tool-pen")), words.active.clone());
        }
        row
    }

    // ---------------------------------------------------------------------------------------------------------------
    // Drops

    /// A reorder as the list reports it: the rows it moves, the position among the rows that remain,
    /// and the tree's destination parent row (`None` at root).
    struct Reorder<'a> {
        grabbed: LayerKey,
        keys: &'a [LayerKey],
        /// Raw insertion gap in `lines.rows` when known (from `List::accepts`).
        insert: Option<usize>,
        to: usize,
        parent: Option<LayerKey>,
    }

    /// Maps a move's gap into `remaining` (rows left after removing only the rows that actually move).
    fn resolve_to(lines: &Lines, mv: &Reorder<'_>, remaining: &[&Line], moving: impl Fn(&LayerKey) -> bool) -> usize {
        if let Some(insert) = mv.insert {
            return lines.rows[..insert.min(lines.rows.len())].iter().filter(|r| !moving(&r.key)).count();
        }
        let remaining_all: Vec<&Line> = lines.rows.iter().filter(|r| !mv.keys.contains(&r.key)).collect();
        let next = remaining_all.get(mv.to.min(remaining_all.len())).map(|r| r.key);
        next.and_then(|key| remaining.iter().position(|r| r.key == key)).unwrap_or(remaining.len())
    }

    /// The objects a drag of the row `grabbed` carries: the selected objects that share its parent when it is selected
    /// (back to front), else the row alone.
    fn dragged_objects(lines: &Lines, selected: &[ItemId], grabbed: &Line, id: ItemId) -> Vec<ItemId> {
        if !selected.contains(&id) {
            return vec![id];
        }
        lines
            .rows
            .iter()
            .rev()
            .filter(|r| r.layer == grabbed.layer && r.group == grabbed.group)
            .filter_map(|r| match r.key {
                LayerKey::Object(other) if selected.contains(&other) => Some(other),
                _ => None,
            })
            .collect()
    }

    /// Whether `line` sits inside any object in `keys` (the dragged groups' open children).
    fn is_descendant_of_any(lines: &Lines, line: &Line, keys: &[LayerKey]) -> bool {
        let mut cur = line.group;
        while let Some(g) = cur {
            let key = LayerKey::Object(g);
            if keys.contains(&key) {
                return true;
            }
            cur = lines.line(&key).and_then(|l| l.group);
        }
        false
    }

    /// Where a layer dropped between the rows that remain goes: a gap between two layers' blocks.
    fn layer_landing(doc: &Document, src: LayerId, remaining: &[&Line], to: usize) -> Option<(LayersDrag, DropAt)> {
        if remaining.get(to).is_some_and(|next| !matches!(next.key, LayerKey::Layer(_))) {
            return None;
        }
        let slot = remaining[..to].iter().filter(|r| matches!(r.key, LayerKey::Layer(_))).count();
        let from = doc.layers.iter().position(|l| l.id == src)?;
        if slot == from {
            return None;
        }
        // `drop_command` counts a slot among all the layers, the dragged one included.
        let slot = if slot > from { slot + 1 } else { slot };
        Some((LayersDrag::Layer(src), DropAt::LayerSlot(slot)))
    }

    /// Resolve a gap for one destination parent: above its next object, else below its last object (including the open
    /// descendants hanging off that object), or onto the destination layer/group itself when empty or collapsed.
    fn object_landing(above: &[&Line], next: Option<&Line>, group: Option<ItemId>) -> Option<(LayerId, DropAt)> {
        let at_object = |line: &Line| matches!(line.key, LayerKey::Object(_));
        if let Some(n) = next.filter(|n| at_object(n) && n.group == group)
            && let LayerKey::Object(id) = n.key
        {
            return Some((n.layer, DropAt::Object { id, above: true }));
        }
        if group.is_none() && next.is_some_and(at_object) {
            return None;
        }
        let before = above.iter().rposition(|r| r.group == group || group.is_some_and(|g| r.key == LayerKey::Object(g)))?;
        let b = above[before];
        // What lies between it and the gap must hang off it: the open members of a group.
        if above[before + 1..].iter().any(|r| r.depth <= b.depth) || next.is_some_and(|n| n.depth > b.depth) {
            return None;
        }
        match b.key {
            LayerKey::Object(id) if group == Some(id) => Some((b.layer, DropAt::OntoGroup(id))),
            LayerKey::Object(id) => Some((b.layer, DropAt::Object { id, above: false })),
            LayerKey::Layer(layer) => Some((layer, DropAt::OntoLayer(layer))),
        }
    }

    /// The drop a reorder makes, `None` where it cannot land: objects land on a locked or hidden layer only with `force`
    /// (Cmd/Ctrl held).
    fn landing(panel: &Panel, lines: &Lines, mv: &Reorder<'_>, force: bool) -> Option<(LayersDrag, DropAt)> {
        let id = match mv.grabbed {
            // Only the grabbed layer moves, so the gap is placed among every row but its own.
            LayerKey::Layer(src) => {
                let others: Vec<&Line> = lines.rows.iter().filter(|r| r.key != mv.grabbed).collect();
                let at = resolve_to(lines, mv, &others, |key| *key == mv.grabbed);
                return layer_landing(&panel.doc, src, &others, at);
            }
            LayerKey::Object(id) => id,
        };
        let grabbed = lines.line(&mv.grabbed)?;
        let group = match mv.parent {
            Some(LayerKey::Object(group)) => Some(group),
            _ => None,
        };
        let ids = dragged_objects(lines, &panel.selected, grabbed, id);
        if group != grabbed.group && !designcraft_engine::cmd::can_reparent(&panel.doc, &ids, group) {
            return None;
        }
        let moving: Vec<LayerKey> = ids.iter().map(|id| LayerKey::Object(*id)).collect();
        let remaining: Vec<&Line> = lines.rows.iter().filter(|r| !moving.contains(&r.key)).collect();
        let to = resolve_to(lines, mv, &remaining, |key| moving.contains(key));
        let (above_raw, below_raw) = remaining.split_at(to);
        let above: Vec<&Line> = above_raw.iter().copied().filter(|r| !is_descendant_of_any(lines, r, &moving)).collect();
        let next = below_raw.iter().copied().find(|r| !is_descendant_of_any(lines, r, &moving));
        let (layer, at) = object_landing(&above, next, group)?;
        if panel.layer_closed(layer) && !force {
            return None;
        }
        Some((LayersDrag::Objects { ids, group: grabbed.group }, at))
    }

    /// The layer a drop of the selection onto the row `at` moves it to; locked and hidden layers take it only with `force`.
    fn selection_target(panel: &Panel, lines: &Lines, at: &PlaceAt<LayerKey>, force: bool) -> Option<LayerId> {
        let layer = lines.line(at.key()?)?.layer;
        (force || !panel.layer_closed(layer)).then_some(layer)
    }

    // ---------------------------------------------------------------------------------------------------------------
    // What the list reports

    /// The command a flipped eye or lock cell runs; none while the cell already holds the state it landed on.
    fn toggle_command(lines: &Lines, key: LayerKey, eye: bool, on: bool) -> Option<Command> {
        let line = lines.line(&key)?;
        if (if eye { line.on } else { line.locked }) == on {
            return None;
        }
        Some(match (key, eye) {
            (LayerKey::Layer(id), true) => ("layer.set", json!({"id": id.0, "visible": on})),
            (LayerKey::Layer(id), false) => ("layer.set", json!({"id": id.0, "locked": on})),
            (LayerKey::Object(id), true) => ("object.setFlags", json!({"ids": [id.0], "hidden": !on})),
            (LayerKey::Object(id), false) => ("object.setFlags", json!({"ids": [id.0], "locked": on})),
        })
    }

    /// The text a row's rename field opens with: the object's own name, or the label it shows without its brackets.
    fn rename_draft(panel: &Panel, key: &LayerKey) -> Option<String> {
        let LayerKey::Object(id) = key else { return None };
        let it = panel.doc.item(*id)?;
        Some(if it.name.is_empty() { item_label(&panel.doc, it).trim_start_matches('<').trim_end_matches('>').to_owned() } else { it.name.clone() })
    }

    /// The command a committed rename runs. An unedited draft keeps an unnamed object unnamed; an empty name goes back
    /// to the automatic label.
    fn rename_command(panel: &Panel, key: &LayerKey, name: &str) -> Option<Command> {
        let LayerKey::Object(id) = key else { return None };
        let name = name.trim();
        let it = panel.doc.item(*id)?;
        let unedited = rename_draft(panel, key).is_some_and(|draft| draft.trim() == name);
        (!unedited && name != it.name).then(|| ("object.rename", json!({"id": id.0, "name": name})))
    }

    /// The command a drop on the row `at` runs: the selection moves to the row's layer.
    fn dropped_command(panel: &Panel, lines: &Lines, at: &PlaceAt<LayerKey>, force: bool) -> Option<Command> {
        let layer = selection_target(panel, lines, at, force)?;
        drop_command(&LayersDrag::Selection, DropAt::OntoLayer(layer), &panel.doc, &panel.selected)
    }

    /// The command a click on the selection square of `key` runs, with `add` for Shift or Cmd/Ctrl held.
    fn square_command(panel: &Panel, key: LayerKey, add: bool) -> Command {
        match key {
            LayerKey::Layer(layer) => {
                let ids: Vec<u64> = panel.spread.iter().filter(|i| i.layer == layer).map(|i| i.id.0).collect();
                ("selection.set", json!({"ids": ids}))
            }
            LayerKey::Object(id) => ("selection.set", json!({"ids": [id.0], "add": add})),
        }
    }

    /// What one pass of the list asks for, in the order the list reported it.
    struct Reported {
        commands: Vec<Command>,
        /// A right-click asked for a menu: what it is for.
        menu: Option<MenuFor>,
        /// The rows a pick left selected, when the pass changed the selection.
        picked: Option<Selection<LayerKey>>,
        /// What the status line says.
        status: Option<&'static str>,
    }

    /// The value a gesture ended with: a one-step change or a commit.
    fn settled<T>(edit: EditEvent<T>) -> Option<T> {
        match edit {
            EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } => Some(after),
            _ => None,
        }
    }

    /// The list's selection before and after the pass.
    struct Picks<'a> {
        before: &'a Selection<LayerKey>,
        after: &'a Selection<LayerKey>,
    }

    /// The commands the list's events run, and the memory they change. The selection runs one command, for the pass's
    /// last change, from what the pass left selected.
    fn apply(
        ctx: &egui::Context,
        panel: &Panel,
        lines: &Lines,
        memory: &mut Memory,
        picks: Picks<'_>,
        events: Vec<Event>,
        keyboard_reorder: Option<(usize, Option<usize>)>,
    ) -> Reported {
        let mut reported = Reported { commands: Vec::new(), menu: None, picked: None, status: None };
        let mut toggles: Vec<(LayerKey, bool, bool)> = Vec::new();
        let last_pick = events.iter().rposition(|event| matches!(event, CollectionEvent::Selection { .. }));
        for (index, event) in events.into_iter().enumerate() {
            match event {
                CollectionEvent::Selection { change, .. } => {
                    match &change {
                        SelectionChange::Set(keys) => memory.lead = keys.last().copied(),
                        SelectionChange::Toggle(key) => memory.lead = Some(*key),
                        _ => {}
                    }
                    if Some(index) == last_pick {
                        let (kept, command) = one_kind(picks.before, picks.after, &change);
                        reported.commands.extend(command);
                        reported.picked = Some(kept);
                    }
                }
                CollectionEvent::LeadMoved { key, .. } => memory.lead = Some(key),
                // Enter or a double click; Shift or Cmd only select, and Enter on several rows has no one layer to open.
                CollectionEvent::Activate(LayerKey::Layer(id)) if list_select::applies(ctx) => {
                    if picks.after.items.iter().filter(|key| is_layer(key)).count() > 1 {
                        list_select::select_one_to_apply(ctx, &panel.language);
                        reported.status = Some(list_select::SELECT_ONE_TO_APPLY);
                    } else {
                        reported.commands.push(("app.layerOptionsDialog", json!({"id": id.0})));
                    }
                }
                CollectionEvent::Open(change) => open_rows(lines, memory, &change),
                CollectionEvent::Toggle(edit) => toggles.extend(edit.landed().map(|cell| (cell.key, cell.column == EYE, cell.on))),
                CollectionEvent::Rename(edit) => {
                    reported.commands.extend(settled(edit).and_then(|renamed| rename_command(panel, &renamed.key, &renamed.name)));
                }
                CollectionEvent::ContextMenu(request) => reported.menu = Some(menu_for(request.key)),
                CollectionEvent::EmptyContextMenu { .. } => reported.menu = Some(MenuFor::Empty),
                CollectionEvent::Reorder(edit) => reported.commands.extend(settled(edit).and_then(|mv| {
                    let keyboard = keyboard_reorder.filter(|&(at, _)| at == index);
                    let insert = match keyboard {
                        Some((_, at)) => at,
                        None => {
                            let sig = move_sig(&mv);
                            memory.pointer_insert.take().and_then(|(saved, at)| (saved == sig).then_some(at))
                        }
                    };
                    let mv = Reorder { grabbed: mv.key, keys: &mv.keys, insert, to: mv.to, parent: mv.parent };
                    let force = if keyboard.is_some() { craft_ui_widgets::runtime::pointer::mods(ctx).cmd } else { drop_modifiers(ctx).cmd };
                    let (drag, at) = landing(panel, lines, &mv, force)?;
                    if let Some(LayerKey::Object(dest)) = mv.parent
                        && matches!(drag, LayersDrag::Objects { group, .. } if group != Some(dest))
                    {
                        memory.open.insert(LayerKey::Object(dest), true);
                    }
                    drop_command(&drag, at, &panel.doc, &panel.selected)
                })),
                CollectionEvent::Dropped { at, payload, .. } if payload.get::<DragSelection>().is_some() => {
                    // The drag service can deliver in a later pass, after the held modifiers change.
                    reported.commands.extend(dropped_command(panel, lines, &at, drop_modifiers(ctx).cmd));
                }
                _ => {}
            }
        }
        reported.commands.extend(toggle_commands(lines, toggles));
        reported
    }

    /// What a menu request on `key` is for.
    fn menu_for(key: LayerKey) -> MenuFor {
        match key {
            LayerKey::Layer(id) => MenuFor::Layer(id),
            LayerKey::Object(_) => MenuFor::Object,
        }
    }

    /// The commands the flipped cells run. A sweep reports a cell more than once, and the last report stands.
    fn toggle_commands(lines: &Lines, toggles: Vec<(LayerKey, bool, bool)>) -> Vec<Command> {
        let mut last: Vec<(LayerKey, bool, bool)> = Vec::new();
        for (key, eye, on) in toggles {
            match last.iter_mut().find(|held| held.0 == key && held.1 == eye) {
                Some(held) => held.2 = on,
                None => last.push((key, eye, on)),
            }
        }
        last.into_iter().filter_map(|(key, eye, on)| toggle_command(lines, key, eye, on)).collect()
    }

    /// Opens or closes the group of `change`, every group with Alt held.
    fn open_rows(lines: &Lines, memory: &mut Memory, change: &craft_ui_widgets::contract::OpenChange<LayerKey>) {
        if change.all {
            for line in lines.rows.iter().filter(|line| line.has_children) {
                memory.open.insert(line.key, change.open);
            }
        } else {
            memory.open.insert(change.key, change.open);
        }
    }

    // ---------------------------------------------------------------------------------------------------------------
    // The list

    /// What showing the list returns.
    struct Listed {
        events: Vec<Event>,
        keyboard_reorder: Option<(usize, Option<usize>)>,
        pointer_insert: Option<(MoveSig, usize)>,
        response: Response,
        /// The rect of the row a reveal asked for, to bring into view in the page's own scroll.
        revealed: Option<Rect>,
        squares: Vec<LayerKey>,
    }

    fn columns() -> Vec<ColumnSpec> {
        vec![
            ColumnSpec::toggle(EYE, Label::Empty, ToggleColumn::default()).icon(crate::icons::id("eye")),
            ColumnSpec::toggle(LOCK, Label::Empty, ToggleColumn::default()).icon(crate::icons::id("lock")),
            ColumnSpec::new(NAME, Label::Empty, ColumnWidth::fill(1.0)),
        ]
    }

    /// The first row of the display order that holds the selection.
    fn reveal_key(panel: &Panel, lines: &Lines) -> Option<LayerKey> {
        let shown = panel.shown();
        lines.rows.iter().map(|r| r.key).find(|key| matches!(key, LayerKey::Object(id) if panel.selected.contains(id) || shown.contains(id)))
    }

    /// What the list is shown with beside the panel's rows.
    struct Shows<'a> {
        /// The list's id: the focus stop select-by-name arms.
        id: egui::Id,
        names: &'a NameSelect,
        reveal: Option<LayerKey>,
    }

    fn list(ui: &mut Ui, panel: &Panel, lines: &Lines, selection: &mut Selection<LayerKey>, shows: Shows<'_>) -> Listed {
        let reveal = shows.reveal;
        let words = Words::of(&panel.language);
        let squares: RefCell<Vec<LayerKey>> = RefCell::new(Vec::new());
        let keyboard_check = Cell::new(false);
        let last_insert: Cell<Option<usize>> = Cell::new(None);
        let keyboard_insert: Cell<Option<usize>> = Cell::new(None);
        let pointer_insert: RefCell<Option<(MoveSig, usize)>> = RefCell::new(None);
        let accepted_keyboard_reorder = Cell::new(false);
        let ctx = ui.ctx().clone();
        let shown = panel.shown();
        let objects_selected = !panel.selected.is_empty();
        let sel_layers: Vec<LayerId> = panel.selected.iter().filter_map(|i| panel.doc.item(*i).map(|it| it.layer)).collect();
        let mut widget = list_select::multi(List::<LayerKey>::new(crate::i18n::tr(&panel.language, "Layers").to_owned()), shows.names)
            .id(shows.id)
            .tree(true)
            .natural_height(true)
            .sizing(Sizing::FillWidth)
            .header(false)
            .columns(columns())
            .rename(true)
            .slow_click_rename(true)
            // A right-click opens the row's menu and picks nothing: a pick activates its layer, and the menu of a row
            // that isn't the active layer offers Merge into Active Layer.
            .primary_picks(true)
            .reorder(ReorderRule::new().into_groups())
            .selection(Bind::bound(selection))
            .can_rename(|key: &LayerKey| matches!(key, LayerKey::Object(_)))
            .rename_draft(|key: &LayerKey| rename_draft(panel, key))
            .accepts(|_drag: &ListDrag<LayerKey>, over: Option<&LayerKey>, insert: usize| {
                // The pinned List passes a row under a pointer gap in a nonempty collection, and None for a stacking key.
                keyboard_check.set(over.is_none() && !lines.rows.is_empty());
                last_insert.set(Some(insert));
                true
            })
            .accepts_move(|mv: &ReorderMove<LayerKey>| {
                let keyboard = keyboard_check.get();
                let insert = last_insert.get();
                let force = if keyboard { craft_ui_widgets::runtime::pointer::mods(&ctx).cmd } else { drop_modifiers(&ctx).cmd };
                let req = Reorder { grabbed: mv.key, keys: &mv.keys, insert, to: mv.to, parent: mv.parent };
                let accepted = landing(panel, lines, &req, force).is_some();
                if accepted && let Some(insert) = insert {
                    if keyboard {
                        accepted_keyboard_reorder.set(true);
                        keyboard_insert.set(Some(insert));
                    } else {
                        *pointer_insert.borrow_mut() = Some((move_sig(mv), insert));
                    }
                }
                accepted
            })
            .drag_payload(|drag: &ListDrag<LayerKey>| match drag.grabbed {
                LayerKey::Layer(id) => Some(DragLayer(id)),
                LayerKey::Object(_) => None,
            })
            .takes_drop(DropKind::new(DropPlace::Onto, |_: &DragSelection, at: &PlaceAt<LayerKey>| {
                selection_target(panel, lines, at, drop_modifiers(&ctx).cmd).is_some()
            }));
        if let Some(key) = reveal {
            widget = widget.reveal(key);
        }
        let out = widget.show_items(ui, lines, &mut |key, icx| {
            let line = &lines.rows[icx.at];
            let is_active = *key == LayerKey::Layer(panel.active);
            let square_on = match line.key {
                LayerKey::Layer(layer) => sel_layers.contains(&layer),
                LayerKey::Object(id) => panel.selected.contains(&id) || shown.contains(&id),
            };
            let facts = Facts { active: is_active, square_on, highlight: is_active && objects_selected };
            row_of(line, facts, &words, &squares).cells(icx.cells()).state(icx.row.clone())
        });
        let revealed = reveal.and_then(|key| out.shown.iter().find(|row| row.key == key).map(|row| row.rect));
        // At this framework pin a stacking key emits exactly one Reorder after acceptance, after any pointer drop.
        // Both sources use the same event, so only the last Reorder can be the accepted stacking key.
        let keyboard_reorder = accepted_keyboard_reorder
            .get()
            .then(|| out.events.iter().rposition(|event| matches!(event, CollectionEvent::Reorder(_))))
            .flatten()
            .map(|at| (at, keyboard_insert.get()));
        Listed {
            events: out.events,
            keyboard_reorder,
            pointer_insert: pointer_insert.into_inner(),
            response: out.response,
            revealed,
            squares: squares.into_inner(),
        }
    }

    // ---------------------------------------------------------------------------------------------------------------
    // The layer menu

    /// A row of the list's menu.
    enum MenuEntry {
        Rule,
        Item(String, Command),
        /// Arms select-by-name.
        SelectByName(String),
    }

    /// What a row of the list's menu asked for.
    enum MenuRan {
        Command(Command),
        SelectByName,
    }

    /// The menu of `layer`. With several layer rows selected and `layer` among them, Delete Layer and Merge Layers act on
    /// all of them.
    fn menu_entries(panel: &Panel, layer: &designcraft_doc::Layer, picked: &ListSelection<LayerId>) -> Vec<MenuEntry> {
        let tr = |text: &str| crate::i18n::tr(&panel.language, text).to_owned();
        let id = layer.id.0;
        let named = |text: &str| tr(text).replace("{name}", &layer.name);
        let targets: Vec<u64> = picked.targets(&layer.id, |l| Some(l.0));
        let delete = if targets.len() > 1 {
            MenuEntry::Item(tr("Delete {n} Layers").replace("{n}", &targets.len().to_string()), ("layer.delete", json!({"ids": targets})))
        } else {
            MenuEntry::Item(tr("Delete Layer"), ("layer.delete", json!({"id": id})))
        };
        let mut entries = vec![
            MenuEntry::Item(named("Layer Options for \"{name}\"…"), ("app.layerOptionsDialog", json!({"id": id}))),
            MenuEntry::Rule,
            MenuEntry::Item(named("Duplicate Layer \"{name}\""), ("layer.duplicate", json!({"id": id}))),
            delete,
            MenuEntry::Item(tr("Move Selection Here"), ("object.setLayer", json!({"layer": id}))),
            MenuEntry::Rule,
        ];
        if picked.len() > 1 && picked.contains(&layer.id) {
            let into = if picked.contains(&panel.active) { Some(panel.active) } else { picked.first_picked().copied() };
            let ids: Vec<u64> = picked.keys().iter().map(|l| l.0).collect();
            entries.push(MenuEntry::Item(tr("Merge Layers"), ("layer.merge", json!({"ids": ids, "into": into.map(|l| l.0)}))));
        } else if panel.active != layer.id {
            let merge = json!({"ids": [panel.active.0, id], "into": panel.active.0});
            entries.push(MenuEntry::Item(tr("Merge into Active Layer"), ("layer.merge", merge)));
        }
        for (label, key) in [("Hide Others", "hide"), ("Lock Others", "lock"), ("Show All Layers", "show"), ("Unlock All Layers", "unlock")] {
            entries.push(MenuEntry::Item(tr(label), ("layer.others", json!({"id": id, key: true}))));
        }
        entries.push(MenuEntry::Item(tr("Delete Unused Layers"), ("layer.deleteUnused", json!({}))));
        entries.push(MenuEntry::Rule);
        entries.push(MenuEntry::SelectByName(tr(list_select::SELECT_BY_NAME)));
        entries
    }

    /// Shows the menu `menu` asked for from the list's response and returns what a row of it ran: a layer row's menu, or
    /// Select by Name alone for an object row and the empty space.
    fn list_menu(ui: &mut Ui, panel: &Panel, picked: &ListSelection<LayerId>, menu: MenuFor, opener: &Response) -> Option<MenuRan> {
        let tr = |text: &str| crate::i18n::tr(&panel.language, text).to_owned();
        let (title, entries) = match menu {
            MenuFor::Layer(layer) => (tr("Layer"), menu_entries(panel, panel.doc.layer(layer)?, picked)),
            MenuFor::Object | MenuFor::Empty => (tr("Layers"), vec![MenuEntry::SelectByName(tr(list_select::SELECT_BY_NAME))]),
        };
        let shown = Menu::context(title, opener).show(ui, |ui, _| {
            let mut ran = None;
            for (at, entry) in entries.iter().enumerate() {
                match entry {
                    MenuEntry::Rule => {
                        Divider::horizontal().show(ui);
                    }
                    MenuEntry::Item(label, _) | MenuEntry::SelectByName(label) => {
                        if MenuItem::new(label.clone()).show(ui).ran {
                            ran = Some(at);
                        }
                    }
                }
            }
            ran
        });
        match shown.inner.flatten().and_then(|at| entries.into_iter().nth(at)) {
            Some(MenuEntry::Item(_, command)) => Some(MenuRan::Command(command)),
            Some(MenuEntry::SelectByName(_)) => Some(MenuRan::SelectByName),
            _ => None,
        }
    }

    // ---------------------------------------------------------------------------------------------------------------
    // The footer

    /// The footer bar: the page and layer count at its start, Delete Layer and Create New Layer at its end. Delete Layer
    /// deletes the selected layer rows, else the active layer. A layer row dropped on Create New Layer is duplicated.
    fn footer(ui: &mut Ui, panel: &Panel, picked: &ListSelection<LayerId>) -> Vec<Command> {
        let tr = |text: &str| crate::i18n::tr(&panel.language, text).to_owned();
        let layers = crate::i18n::count_label(&panel.language, if panel.doc.layers.len() == 1 { "layer" } else { "layers" }, panel.doc.layers.len());
        let status = if panel.location.is_empty() { layers } else { format!("{}, {layers}", panel.location) };
        let actions = [
            FooterAction::new(
                IconSpec::svg(crate::icons::id("trash")),
                if picked.len() > 1 { tr("Delete {n} Layers").replace("{n}", &picked.len().to_string()) } else { tr("Delete Layer") },
            ),
            FooterAction::new(IconSpec::svg(crate::icons::id("plus")), tr("Create New Layer")).accepts_drops::<DragLayer>(|_| true),
        ];
        let (bar, _) = FooterBar::actions(actions).id_salt("layers_footer").show_footer_leading(ui, |ui, _| {
            Text::new(status.clone()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
        });
        let mut commands = Vec::new();
        match bar.picked {
            Some(0) if picked.is_empty() => commands.push(("layer.delete", json!({"id": panel.active.0}))),
            Some(0) => commands.push(("layer.delete", json!({"ids": picked.keys().iter().map(|l| l.0).collect::<Vec<_>>()}))),
            Some(1) => commands.push(("layer.new", json!({}))),
            _ => {}
        }
        if let Some(dropped) = &bar.dropped
            && dropped.index == 1
            && let Some(DragLayer(id)) = dropped.payload::<DragLayer>()
        {
            commands.push(("layer.duplicate", json!({"id": id.0})));
        }
        commands
    }

    // ---------------------------------------------------------------------------------------------------------------

    pub(super) fn show(app: &mut DesignApp, ui: &mut Ui) {
        let Some(panel) = Panel::of(app) else { return };
        let memory_id = egui::Id::unique(("layers_panel", panel.identity));
        let mut memory: Memory = ui.data(|d| d.get_temp(memory_id)).unwrap_or_default();
        let reveal = reveal_selection(&panel, &mut memory);
        let lines = Lines::build(&panel.doc, &panel.spread, &memory, panel.active);
        // Picked layer rows stay shown until the object selection they were picked over or the active layer changes (a
        // new layer, Undo), so Delete Layer never takes rows the user no longer sees as the target.
        let over = panel.selected_ids();
        let lists = &mut app.ui.lists;
        let picked = lists.layers.of(panel.identity);
        let base = lists.layer_picks.entry(panel.identity).or_default();
        if !picked.is_empty() && !base.holds(&over, panel.active) {
            picked.clear();
        }
        picked.settle(|id| panel.doc.layer(*id).is_some());
        let mut selection = shown_selection(&panel, &lines, picked, memory.lead);
        let before = selection.clone();
        let reveal = reveal.then(|| reveal_key(&panel, &lines)).flatten();
        let list_id = egui::Id::unique(("layers_list", panel.identity));
        let mut names = NameSelect::load(ui.ctx(), list_id, &panel.language);
        let held = names.before(ui, memory.list_rect.unwrap_or(Rect::NOTHING), list_id);
        let mut listed = list(ui, &panel, &lines, &mut selection, Shows { id: list_id, names: &names, reveal });
        names.after(ui, held, before.clone(), &mut selection, &mut listed.events);
        if held {
            listed.squares.clear();
        }
        memory.list_rect = Some(listed.response.rect);
        if let Some(rect) = listed.revealed {
            ui.scroll_to_rect(rect, Some(egui::Align::Center));
        }
        let mods = craft_ui_widgets::runtime::pointer::mods(ui.ctx());
        let mut commands: Vec<Command> = listed.squares.iter().map(|key| square_command(&panel, *key, mods.shift || mods.cmd)).collect();
        let picks = Picks { before: &before, after: &selection };
        if let Some(pending) = listed.pointer_insert {
            memory.pointer_insert = Some(pending);
        }
        let reported = apply(ui.ctx(), &panel, &lines, &mut memory, picks, listed.events, listed.keyboard_reorder);
        commands.extend(reported.commands);
        let picked = app.ui.lists.layers.of(panel.identity);
        if let Some(kept) = reported.picked {
            if kept.items.iter().all(is_layer) && !kept.items.is_empty() {
                let id = |key: &LayerKey| match key {
                    LayerKey::Layer(id) => Some(*id),
                    LayerKey::Object(_) => None,
                };
                *picked.bound() =
                    Selection::new(kept.items.iter().filter_map(id).collect(), kept.lead.as_ref().and_then(id), kept.anchor.as_ref().and_then(id));
                // The pick's own `layer.activate` makes its lead the active layer.
                let active = picked.lead().copied();
                app.ui.lists.layer_picks.insert(panel.identity, crate::list_select::LayerPick { over, active });
            } else {
                picked.clear();
            }
        }
        let picked = app.ui.lists.layers.of(panel.identity);
        picked.settle(|id| panel.doc.layer(*id).is_some());
        if let Some(menu) = reported.menu {
            memory.menu = Some(menu);
        }
        if let Some(menu) = memory.menu {
            match list_menu(ui, &panel, &app.ui.lists.layers, menu, &listed.response) {
                Some(MenuRan::Command(command)) => commands.push(command),
                Some(MenuRan::SelectByName) => names.arm(ui.ctx(), list_id),
                None => {}
            }
        }
        commands.extend(footer(ui, &panel, &app.ui.lists.layers));
        names.keep(ui.ctx());
        ui.data_mut(|d| d.insert_temp(memory_id, memory));
        if let Some(status) = reported.status {
            app.status(crate::i18n::tr(&panel.language, status));
        }
        for (id, params) in commands {
            // A refusal (deleting every layer) says why on the status line.
            if let Err(e) = app.run(id, params) {
                app.status_error(crate::i18n::tr(&panel.language, "Layers"), e);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A document with objects `a`, `b` and a group `g` of `m1`, `m2` on Layer 1, and `x` on Art (the active layer above).
        struct Scene {
            app: DesignApp,
            a: ItemId,
            b: ItemId,
            g: ItemId,
            x: ItemId,
            art: LayerId,
        }

        fn scene() -> Scene {
            let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({})).unwrap();
            let frame = |app: &mut DesignApp| ItemId(app.run("frame.create", json!({"rect": [0, 0, 10, 10]})).unwrap()["id"].as_u64().unwrap());
            let (a, b, m1, m2) = (frame(&mut app), frame(&mut app), frame(&mut app), frame(&mut app));
            let g = ItemId(app.run("object.group", json!({"ids": [m1.0, m2.0]})).unwrap()["id"].as_u64().unwrap());
            let art = LayerId(app.run("layer.new", json!({"name": "Art"})).unwrap()["id"].as_u64().unwrap());
            let x = frame(&mut app);
            app.run("selection.set", json!({"ids": []})).unwrap();
            Scene { app, a, b, g, x, art }
        }

        /// The panel's rows with every layer and the group open.
        fn rows(scene: &Scene) -> (Panel, Lines) {
            let panel = Panel::of(&scene.app).unwrap();
            let mut memory = Memory::default();
            for l in &panel.doc.layers {
                memory.open.insert(LayerKey::Layer(l.id), true);
            }
            memory.open.insert(LayerKey::Object(scene.g), true);
            let lines = Lines::build(&panel.doc, &panel.spread, &memory, panel.active);
            (panel, lines)
        }

        fn at(lines: &Lines, key: LayerKey) -> usize {
            lines.index[&key]
        }

        /// The drop of `keys` (grabbed at `grabbed`) released in the gap before row `insert` inside `parent`.
        fn gap_in(
            panel: &Panel,
            lines: &Lines,
            grabbed: LayerKey,
            keys: &[LayerKey],
            insert: usize,
            parent: Option<LayerKey>,
            force: bool,
        ) -> Option<(LayersDrag, DropAt)> {
            let before = lines.rows[..insert].iter().filter(|r| keys.contains(&r.key)).count();
            landing(panel, lines, &Reorder { grabbed, keys, insert: Some(insert), to: insert - before, parent }, force)
        }

        /// The drop of `keys` (grabbed at `grabbed`) released in the gap before row `insert` at layer level.
        fn gap(panel: &Panel, lines: &Lines, grabbed: LayerKey, keys: &[LayerKey], insert: usize, force: bool) -> Option<(LayersDrag, DropAt)> {
            gap_in(panel, lines, grabbed, keys, insert, None, force)
        }

        #[test]
        fn objects_land_above_the_object_under_the_gap_and_take_their_selected_siblings() {
            let mut scene = scene();
            let (a, b, x) = (LayerKey::Object(scene.a), LayerKey::Object(scene.b), LayerKey::Object(scene.x));
            let (panel, lines) = rows(&scene);
            let got = gap(&panel, &lines, a, &[a], at(&lines, b), false);
            assert_eq!(got, Some((LayersDrag::Objects { ids: vec![scene.a], group: None }, DropAt::Object { id: scene.b, above: true })));
            // A selected object drags the selected objects of its layer, back to front, to the other layer.
            scene.app.run("selection.set", json!({"ids": [scene.a.0, scene.b.0]})).unwrap();
            let (panel, lines) = rows(&scene);
            let got = gap(&panel, &lines, a, &[a, b], at(&lines, x), false);
            assert_eq!(got, Some((LayersDrag::Objects { ids: vec![scene.a, scene.b], group: None }, DropAt::Object { id: scene.x, above: true })));
        }

        #[test]
        fn objects_can_enter_ordinary_groups_and_members_can_land_on_the_layer() {
            let mut scene = scene();
            let a = LayerKey::Object(scene.a);
            let g_key = LayerKey::Object(scene.g);
            let (panel, lines) = rows(&scene);
            let members: Vec<ItemId> = lines
                .rows
                .iter()
                .filter(|r| r.group == Some(scene.g))
                .filter_map(|r| match r.key {
                    LayerKey::Object(id) => Some(id),
                    LayerKey::Layer(_) => None,
                })
                .collect();
            assert_eq!(members.len(), 2, "the open group lists its members");
            let (first, second) = (LayerKey::Object(members[0]), LayerKey::Object(members[1]));
            // A top-level object landing inside an open ordinary group targets that group.
            let entered = gap_in(&panel, &lines, a, &[a], at(&lines, first), Some(g_key), false).expect("outsiders can enter an ordinary group");
            assert_eq!(entered, (LayersDrag::Objects { ids: vec![scene.a], group: None }, DropAt::Object { id: members[0], above: true }));
            assert_eq!(
                drop_command(&entered.0, entered.1, &panel.doc, &panel.selected),
                Some(("object.reorder", json!({"ids": [scene.a.0], "above": members[0].0, "group": scene.g.0})))
            );
            // A group cannot land inside itself.
            assert_eq!(gap_in(&panel, &lines, g_key, &[g_key], at(&lines, first), Some(g_key), false), None);
            // A member can still reorder among its group's members.
            let got = gap_in(&panel, &lines, second, &[second], at(&lines, first), Some(g_key), false);
            assert_eq!(
                got,
                Some((LayersDrag::Objects { ids: vec![members[1]], group: Some(scene.g) }, DropAt::Object { id: members[0], above: true }))
            );
            let extracted = gap(&panel, &lines, second, &[second], at(&lines, g_key), false).unwrap();
            assert_eq!(extracted.1, DropAt::Object { id: scene.g, above: true });
            assert_eq!(
                drop_command(&extracted.0, extracted.1, &panel.doc, &panel.selected),
                Some(("object.reorder", json!({"ids": [members[1].0], "above": scene.g.0, "extract": true})))
            );
            assert_eq!(gap(&panel, &lines, second, &[second], 0, false), None, "objects cannot land above layer rows");

            // Dropping onto a collapsed group lands at the top of that group.
            let panel = Panel::of(&scene.app).unwrap();
            let mut memory = Memory::default();
            for l in &panel.doc.layers {
                memory.open.insert(LayerKey::Layer(l.id), true);
            }
            let closed = Lines::build(&panel.doc, &panel.spread, &memory, panel.active);
            let onto = gap_in(&panel, &closed, a, &[a], at(&closed, g_key) + 1, Some(g_key), false).expect("collapsed group takes a center drop");
            assert_eq!(onto.1, DropAt::OntoGroup(scene.g));
            assert_eq!(
                drop_command(&onto.0, onto.1, &panel.doc, &panel.selected),
                Some(("object.reorder", json!({"ids": [scene.a.0], "group": scene.g.0, "index": 0})))
            );

            // A locked group refuses incoming drops.
            scene.app.run("object.setFlags", json!({"ids": [scene.g.0], "locked": true})).unwrap();
            let (panel, lines) = rows(&scene);
            assert_eq!(gap_in(&panel, &lines, a, &[a], at(&lines, first), Some(g_key), false), None);
        }

        #[test]
        fn a_locked_layer_takes_objects_only_with_cmd() {
            let mut scene = scene();
            scene.app.run("layer.set", json!({"id": scene.art.0, "locked": true})).unwrap();
            let (a, x) = (LayerKey::Object(scene.a), LayerKey::Object(scene.x));
            let (panel, lines) = rows(&scene);
            assert_eq!(gap(&panel, &lines, a, &[a], at(&lines, x), false), None);
            assert!(gap(&panel, &lines, a, &[a], at(&lines, x), true).is_some());
        }

        #[test]
        fn a_layer_lands_between_two_layers_blocks_and_not_where_it_already_is() {
            let scene = scene();
            let (panel, lines) = rows(&scene);
            let (art, l1) = (LayerKey::Layer(scene.art), LayerKey::Layer(panel.doc.layers[1].id));
            let end = gap(&panel, &lines, art, &[art], lines.rows.len(), false).expect("below the last layer");
            assert_eq!(drop_command(&end.0, end.1, &panel.doc, &panel.selected), Some(("layer.move", json!({"id": scene.art.0, "to": 1}))));
            assert_eq!(gap(&panel, &lines, art, &[art], at(&lines, l1), false), None, "it is already above Layer 1");
            assert_eq!(gap(&panel, &lines, art, &[art], at(&lines, LayerKey::Object(scene.x)), false), None, "not among another layer's objects");
        }

        #[test]
        fn a_selection_dropped_on_a_row_goes_to_that_rows_layer() {
            let mut scene = scene();
            scene.app.run("selection.set", json!({"ids": [scene.a.0]})).unwrap();
            let (panel, lines) = rows(&scene);
            let on_object = PlaceAt::Onto(LayerKey::Object(scene.x));
            assert_eq!(selection_target(&panel, &lines, &on_object, false), Some(scene.art));
            assert_eq!(
                dropped_command(&panel, &lines, &on_object, false),
                Some(("object.setLayer", json!({"layer": scene.art.0, "ids": [scene.a.0]})))
            );
            scene.app.run("layer.set", json!({"id": scene.art.0, "locked": true})).unwrap();
            let (panel, lines) = rows(&scene);
            assert_eq!(selection_target(&panel, &lines, &on_object, false), None);
            assert_eq!(selection_target(&panel, &lines, &on_object, true), Some(scene.art));
        }

        #[test]
        fn a_rename_that_keeps_the_automatic_label_or_the_name_runs_nothing() {
            let mut scene = scene();
            let (panel, _) = rows(&scene);
            let key = LayerKey::Object(scene.a);
            assert_eq!(rename_draft(&panel, &key).as_deref(), Some("rectangle"), "the label without its brackets");
            assert_eq!(rename_command(&panel, &key, "rectangle"), None, "unedited");
            assert_eq!(rename_command(&panel, &key, "  Hero "), Some(("object.rename", json!({"id": scene.a.0, "name": "Hero"}))));
            scene.app.run("object.rename", json!({"id": scene.a.0, "name": "Hero"})).unwrap();
            let (panel, _) = rows(&scene);
            assert_eq!(rename_command(&panel, &key, "Hero"), None, "unchanged");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_frames_are_labelled_with_their_first_words() {
        let mut s = designcraft_engine::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap();
        s.execute("text.insert", &json!({"text": "Every page begins as an empty field of possibility"})).unwrap();
        let rect = s.execute("frame.create", &json!({"rect": [36, 236, 300, 400]})).unwrap();
        let doc = &s.doc().unwrap().doc;
        let tf = doc.item(ItemId(r["id"].as_u64().unwrap())).unwrap();
        assert_eq!(item_label(doc, tf), "<Every page begins as an…>");
        let rr = doc.item(ItemId(rect["id"].as_u64().unwrap())).unwrap();
        assert_eq!(item_label(doc, rr), "<rectangle>");
    }

    /// The label reads the story only as far as it needs and still shows what a scan of the
    /// whole text would: the same words and the same "…".
    #[test]
    fn first_words_match_a_scan_of_the_whole_text() {
        fn whole(text: &str, max: usize) -> Option<String> {
            let mapped: String = text.chars().map(|c| if c.is_control() || ('\u{E000}'..='\u{F8FF}').contains(&c) { ' ' } else { c }).collect();
            let words = mapped.split_whitespace().collect::<Vec<_>>().join(" ");
            if words.is_empty() {
                return None;
            }
            let mut short = String::new();
            for w in words.split(' ') {
                if !short.is_empty() && short.chars().count() + 1 + w.chars().count() > max {
                    break;
                }
                if !short.is_empty() {
                    short.push(' ');
                }
                short.push_str(w);
            }
            let short: String = short.chars().take(max).collect();
            let ell = if short.chars().count() < words.chars().count() { "…" } else { "" };
            Some(format!("{short}{ell}"))
        }
        let long_word = "x".repeat(40);
        let exact = "y".repeat(LABEL_CHARS);
        let texts = [
            String::new(),
            "   \n\t ".into(),
            "One".into(),
            "Every page begins as an empty field of possibility".into(),
            "  leading and trailing   \r\n  ".into(),
            "tab\tand\u{2029}paragraph\u{2028}line\u{000B}breaks".into(),
            "marker\u{E000}between\u{F8FF}words\u{FEFF}".into(),
            "\u{0}\u{1}nul start".into(),
            long_word.clone(),
            format!("{long_word} after"),
            format!("short {long_word}"),
            exact.clone(),
            format!("{exact} more"),
            format!("{exact}   \n "),
            format!("{} z", "w".repeat(LABEL_CHARS - 2)),
            format!("{} zz", "w".repeat(LABEL_CHARS - 2)),
            "éèà ünïcödé wörds änd möre wörds hérë".into(),
            "漢字のテキストはスペースなしで続くことがよくありますがこれは長いです".into(),
            "emoji 🎉🎉 in 👩‍👩‍👧 a run of text that goes on".into(),
            "a b c d e f g h i j k l m n o p q r s t u v w x y z".into(),
        ];
        for t in &texts {
            assert_eq!(first_words(t, LABEL_CHARS), whole(t, LABEL_CHARS), "{t:?}");
        }
    }
}

/// The panel on the installed framework, driven with real pointer and key events.
#[cfg(test)]
mod framework_tests {
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };

    type Window = Harness<'static, DesignApp>;

    fn app() -> DesignApp {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.run("file.new", json!({})).unwrap();
        app
    }

    /// The panel alone on a context that has the framework's runtime, as the desktop shell runs it.
    fn open(mut app: DesignApp) -> Window {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(320.0, 600.0)).with_step_dt(0.05).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                show(app, ui);
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        steps(&mut h, 4);
        h
    }

    fn steps(h: &mut Window, count: usize) {
        for _ in 0..count {
            let mut raw = std::mem::take(h.input_mut());
            let ctx = h.ctx.clone();
            h.state_mut().raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.step();
        }
    }

    fn event(h: &mut Window, event: Event) {
        let mut raw = std::mem::take(h.input_mut());
        raw.events.push(event);
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }

    fn button(pos: egui::Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) -> Event {
        Event::PointerButton { pos, button, pressed, modifiers }
    }

    fn click_with(h: &mut Window, at: egui::Pos2, which: PointerButton) {
        event(h, Event::PointerMoved(at));
        event(h, button(at, which, true, Modifiers::NONE));
        event(h, button(at, which, false, Modifiers::NONE));
        steps(h, 3);
    }

    fn click_at(h: &mut Window, at: egui::Pos2) {
        click_with(h, at, PointerButton::Primary);
    }

    /// Two clicks in a row, a frame apart.
    fn double_click(h: &mut Window, at: egui::Pos2) {
        event(h, Event::PointerMoved(at));
        for _ in 0..2 {
            event(h, button(at, PointerButton::Primary, true, Modifiers::NONE));
            event(h, button(at, PointerButton::Primary, false, Modifiers::NONE));
        }
        steps(h, 3);
    }

    /// Presses at `from`, drags to `to` in steps and releases, with `mods` held.
    fn drag_with(h: &mut Window, from: egui::Pos2, to: egui::Pos2, mods: Modifiers) {
        if mods != Modifiers::NONE {
            event(h, Event::ModifiersChanged(mods));
        }
        event(h, Event::PointerMoved(from));
        steps(h, 2);
        event(h, button(from, PointerButton::Primary, true, mods));
        steps(h, 1);
        for k in 1..=8 {
            event(h, Event::PointerMoved(from.lerp(to, k as f32 / 8.0)));
        }
        steps(h, 2);
        event(h, button(to, PointerButton::Primary, false, mods));
        if mods != Modifiers::NONE {
            event(h, Event::ModifiersChanged(Modifiers::NONE));
        }
        steps(h, 3);
    }

    fn drag(h: &mut Window, from: egui::Pos2, to: egui::Pos2) {
        drag_with(h, from, to, Modifiers::NONE);
    }

    /// The centre of the node named `label`. A row names several nodes (the row, its cells, its toggles' button and switch
    /// views): the row itself when `label` is a row, else the button.
    fn center(h: &Window, label: &str) -> egui::Pos2 {
        rect_of(h, label).center()
    }

    /// The rectangle of the node named `label`; see [`center`].
    fn rect_of(h: &Window, label: &str) -> egui::Rect {
        let nodes: Vec<_> = h.query_all_by_label(label).collect();
        let pick = [egui::accesskit::Role::TreeItem, egui::accesskit::Role::Button]
            .into_iter()
            .find_map(|role| nodes.iter().find(|n| n.accesskit_node().role() == role))
            .or(nodes.first())
            .unwrap_or_else(|| panic!("no node named {label}"));
        pick.rect()
    }

    fn shows(h: &Window, label: &str) -> bool {
        h.query_all_by_label(label).next().is_some()
    }

    fn journal(h: &Window, command: &str) -> usize {
        h.state().session.journal.iter().filter(|(id, _)| id == command).count()
    }

    fn doc(h: &Window) -> &Document {
        &h.state().session.active().unwrap().doc
    }

    fn layer_names(h: &Window) -> Vec<String> {
        doc(h).layers.iter().map(|l| l.name.clone()).collect()
    }

    fn layer_of(h: &Window, id: ItemId) -> LayerId {
        doc(h).item(id).unwrap().layer
    }

    fn frame(app: &mut DesignApp) -> ItemId {
        ItemId(app.run("frame.create", json!({"rect": [0, 0, 10, 10]})).unwrap()["id"].as_u64().unwrap())
    }

    fn name(app: &mut DesignApp, id: ItemId, name: &str) {
        app.run("object.rename", json!({"id": id.0, "name": name})).unwrap();
    }

    /// Layers Art (active, empty) and Layer 1, which holds the object `A`.
    fn two_layers() -> (DesignApp, LayerId, ItemId) {
        let mut app = app();
        let a = frame(&mut app);
        name(&mut app, a, "A");
        let art = LayerId(app.run("layer.new", json!({"name": "Art"})).unwrap()["id"].as_u64().unwrap());
        app.run("selection.set", json!({"ids": []})).unwrap();
        (app, art, a)
    }

    #[test]
    fn layers_follow_the_view_between_document_and_parent_spreads() {
        let mut app = app();
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        for (spread, name) in [(SpreadRef::Doc(0), "Page object"), (SpreadRef::Parent(0), "A object"), (SpreadRef::Parent(1), "B object")] {
            let id = app.run("frame.create", json!({"spread": spread, "rect": [36, 36, 100, 100]})).unwrap()["id"].clone();
            app.run("object.rename", json!({"id": id, "name": name})).unwrap();
        }
        app.run("selection.set", json!({"ids": []})).unwrap();
        crate::canvas::show_spread(&mut app, SpreadRef::Doc(0));
        let page_caption = format!("Page: {}, 1 layer", app.session.page_label(0));
        let parent_captions: Vec<_> =
            app.session.active().unwrap().doc.parents.iter().map(|sp| format!("{}, 1 layer", sp.parent.as_ref().unwrap().label())).collect();
        let mut h = open(app);
        for (parent, expected, caption) in [
            (None, "Page object", page_caption.as_str()),
            (Some("A"), "A object", parent_captions[0].as_str()),
            (Some("B"), "B object", parent_captions[1].as_str()),
            (None, "Page object", page_caption.as_str()),
        ] {
            h.state_mut().run("layout.parents.edit", json!({"on": parent.is_some(), "parent": parent})).unwrap();
            if parent.is_none() {
                crate::canvas::show_spread(h.state_mut(), SpreadRef::Doc(0));
            }
            steps(&mut h, 3);
            for name in ["Page object", "A object", "B object"] {
                assert_eq!(shows(&h, name), name == expected, "{expected}: {name}");
            }
            assert!(shows(&h, caption), "the footer follows the spread: {caption}");
        }
    }

    #[test]
    fn layers_panel_edits_only_objects_on_the_parent_in_view() {
        let mut app = app();
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        let mut frame = |spread, name| {
            let id = app.run("frame.create", json!({"spread": spread, "rect": [36, 36, 100, 100]})).unwrap()["id"].as_u64().unwrap();
            app.run("object.rename", json!({"id": id, "name": name})).unwrap();
            ItemId(id)
        };
        let page = frame(SpreadRef::Doc(0), "Page object");
        let a = frame(SpreadRef::Parent(0), "A object");
        let back = frame(SpreadRef::Parent(1), "B back");
        let front = frame(SpreadRef::Parent(1), "B front");
        let before = app.session.active().unwrap().doc.clone();
        app.run("layout.parents.edit", json!({"parent": "B"})).unwrap();
        let mut h = open(app);

        let square = center(&h, "Select");
        click_at(&mut h, square);
        assert_eq!(h.state().session.active().unwrap().selection.items, [back, front]);
        let row = center(&h, "B front");
        click_at(&mut h, row);
        assert_eq!(h.state().session.active().unwrap().selection.items, [front]);

        steps(&mut h, 12);
        start_rename(&mut h, row);
        editor_field(&h).expect("the name field is open").type_text("B front renamed");
        steps(&mut h, 2);
        press_key(&mut h, Key::Enter);
        assert!(shows(&h, "B front renamed"));

        let below = rect_of(&h, "B back");
        let from = center(&h, "B front renamed");
        drag(&mut h, from, egui::pos2(below.center().x, below.bottom() - 1.0));
        let eye = center(&h, "Visibility B front renamed");
        click_at(&mut h, eye);
        let doc = doc(&h);
        assert!(doc.item(front).unwrap().hidden);
        assert_eq!(doc.parents[1].items.iter().map(|it| it.id).collect::<Vec<_>>(), [front, back]);
        for id in [page, a] {
            assert_eq!(serde_json::to_value(doc.item(id)).unwrap(), serde_json::to_value(before.item(id)).unwrap());
        }
    }
    #[test]
    fn a_click_activates_a_layer_and_selects_an_object() {
        let (app, art, a) = two_layers();
        let l1 = app.session.active().unwrap().doc.layers[1].id;
        assert_eq!(app.session.active().unwrap().active_layer, art);
        let mut h = open(app);
        assert!(shows(&h, "Art") && shows(&h, "Layer 1"));
        assert!(!shows(&h, "A"), "Layer 1 starts closed: only the active layer shows its objects");
        let at = center(&h, "Layer 1");
        click_at(&mut h, at);
        assert_eq!(h.state().session.active().unwrap().active_layer, l1, "a click on a layer row activates it");
        assert!(shows(&h, "A"), "and the active layer shows its objects");
        let at = center(&h, "A");
        click_at(&mut h, at);
        assert_eq!(h.state().session.active().unwrap().selection.items, vec![a], "a click on an object row selects it");
    }

    #[test]
    fn an_eye_or_lock_cell_flips_one_flag_with_one_command() {
        let (mut app, art, a) = two_layers();
        app.run("layer.activate", json!({"id": app.session.active().unwrap().doc.layers[1].id.0})).unwrap();
        let mut h = open(app);
        let before = journal(&h, "layer.set");
        let at = center(&h, "Visibility Art");
        click_at(&mut h, at);
        assert!(!doc(&h).layer(art).unwrap().visible);
        let at = center(&h, "Lock Art");
        click_at(&mut h, at);
        assert!(doc(&h).layer(art).unwrap().locked);
        assert_eq!(journal(&h, "layer.set") - before, 2, "one command for each flip");
        let at = center(&h, "Visibility A");
        click_at(&mut h, at);
        assert!(doc(&h).item(a).unwrap().hidden);
        let at = center(&h, "Lock A");
        click_at(&mut h, at);
        assert!(doc(&h).item(a).unwrap().locked);
    }

    #[test]
    fn dragging_a_layer_row_below_the_last_one_reorders_the_layers_in_one_undo_step() {
        let (app, _, _) = two_layers();
        let mut h = open(app);
        assert_eq!(layer_names(&h), ["Art", "Layer 1"]);
        let (from, last) = (center(&h, "Art"), rect_of(&h, "Layer 1"));
        drag(&mut h, from, egui::pos2(last.center().x, last.bottom() - 1.0));
        assert_eq!(layer_names(&h), ["Layer 1", "Art"]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(layer_names(&h), ["Art", "Layer 1"], "one undo step");
    }

    #[test]
    fn a_layer_dropped_on_create_new_layer_is_duplicated() {
        let (app, _, _) = two_layers();
        let mut h = open(app);
        let from = center(&h, "Layer 1");
        let start = h.state().session.journal.len();
        // The drag by hand: the target is measured after the press, once the panel has settled.
        event(&mut h, Event::PointerMoved(from));
        steps(&mut h, 2);
        event(&mut h, button(from, PointerButton::Primary, true, Modifiers::NONE));
        steps(&mut h, 3);
        // The press activates Layer 1, which opens and shows its object: the footer has moved down since it was measured.
        let to = center(&h, "Create New Layer");
        for k in 1..=8 {
            event(&mut h, Event::PointerMoved(from.lerp(to, k as f32 / 8.0)));
        }
        steps(&mut h, 2);
        assert!(
            craft_ui_widgets::runtime::drag::active::<framework::DragLayer>(&h.ctx).is_some(),
            "a layer row drag carries the layer for Create New Layer"
        );
        event(&mut h, button(to, PointerButton::Primary, false, Modifiers::NONE));
        steps(&mut h, 3);
        assert_eq!(
            layer_names(&h),
            ["Art", "Layer 1 copy", "Layer 1"],
            "dragged from {from:?} to {to:?}; commands since: {:?}",
            &h.state().session.journal[start..]
        );
    }

    #[test]
    fn the_footer_buttons_create_and_delete_layers() {
        let (app, _, _) = two_layers();
        let mut h = open(app);
        let at = center(&h, "Create New Layer");
        click_at(&mut h, at);
        assert_eq!(doc(&h).layers.len(), 3);
        let at = center(&h, "Delete Layer");
        click_at(&mut h, at);
        assert_eq!(doc(&h).layers.len(), 2, "the active layer goes");
    }

    fn cmd_click(h: &mut Window, at: egui::Pos2) {
        event(h, Event::ModifiersChanged(Modifiers::COMMAND));
        event(h, Event::PointerMoved(at));
        event(h, button(at, PointerButton::Primary, true, Modifiers::COMMAND));
        event(h, button(at, PointerButton::Primary, false, Modifiers::COMMAND));
        event(h, Event::ModifiersChanged(Modifiers::NONE));
        steps(h, 3);
    }

    /// The layer rows `ui.inspect` reports selected in the Layers list.
    fn picked_layers(h: &Window) -> Vec<LayerId> {
        let st = h.state().session.active().unwrap();
        let report = h.state().ui.lists.report(Some(st));
        report["layers"].as_array().unwrap().iter().filter_map(serde_json::Value::as_u64).map(LayerId).collect()
    }

    fn row_selected(h: &Window, label: &str) -> bool {
        h.query_all_by_label(label)
            .any(|n| n.accesskit_node().role() == egui::accesskit::Role::TreeItem && n.accesskit_node().is_selected() == Some(true))
    }

    /// Guards layer rows picked over an object selection: they stay selected together without touching the objects,
    /// Delete Layer removes them in one undo step, and a new object selection takes the list back to the objects.
    #[test]
    fn layer_rows_picked_over_objects_delete_together_and_give_way_to_a_new_object_selection() {
        let (mut app, art, a) = two_layers();
        let ink = LayerId(app.run("layer.new", json!({"name": "Ink"})).unwrap()["id"].as_u64().unwrap());
        let b = frame(&mut app);
        name(&mut app, b, "B");
        app.run("selection.set", json!({"ids": [a.0]})).unwrap();
        let mut h = open(app);
        let objects = |h: &Window| h.state().session.active().unwrap().selection.items.clone();
        let pick_both = |h: &mut Window| {
            let at = center(h, "Art");
            click_at(h, at);
            let at = center(h, "Ink");
            cmd_click(h, at);
        };

        pick_both(&mut h);
        let picked = picked_layers(&h);
        assert!(picked.len() == 2 && picked.contains(&art) && picked.contains(&ink), "both layer rows read selected: {picked:?}");
        assert_eq!(objects(&h), [a], "picking layer rows leaves the object selection alone");

        h.state_mut().run("selection.set", json!({"ids": [b.0]})).unwrap();
        steps(&mut h, 3);
        assert!(picked_layers(&h).is_empty(), "a new object selection drops the picked layer rows");
        assert!(row_selected(&h, "B"), "and the list follows the objects again");

        pick_both(&mut h);
        let before = doc(&h).layers.len();
        let at = center(&h, "Delete 2 Layers");
        click_at(&mut h, at);
        assert!(doc(&h).layer(art).is_none() && doc(&h).layer(ink).is_none(), "both picked layers go");
        assert!(doc(&h).item(a).is_some(), "the layer that was not picked stays with its object");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(doc(&h).layers.len(), before, "one undo step brings both back");

        // A new layer becomes the active one without touching the objects: the picked rows give way to it.
        steps(&mut h, 3);
        pick_both(&mut h);
        let fresh = LayerId(h.state_mut().run("layer.new", json!({"name": "Fresh"})).unwrap()["id"].as_u64().unwrap());
        assert!(picked_layers(&h).is_empty(), "ui.inspect drops the picked rows before the list draws again");
        steps(&mut h, 3);
        assert!(picked_layers(&h).is_empty(), "a change of the active layer drops the picked rows");
        let at = center(&h, "Delete Layer");
        click_at(&mut h, at);
        assert!(doc(&h).layer(fresh).is_none(), "Delete Layer takes the new active layer");
        assert!(doc(&h).layer(art).is_some() && doc(&h).layer(ink).is_some(), "and leaves the rows picked before it");
    }

    /// Layers Art (active) and Layer 1 with `A`, and `X` on Art; both layers are open for the drags.
    fn objects_on_two_layers() -> (Window, ItemId, ItemId, LayerId, LayerId) {
        let (mut app, art, a) = two_layers();
        let l1 = app.session.active().unwrap().doc.layers[1].id;
        let x = frame(&mut app);
        name(&mut app, x, "X");
        let mut h = open(app);
        let at = center(&h, "Expand Layer 1");
        click_at(&mut h, at);
        (h, a, x, art, l1)
    }

    #[test]
    fn dragging_text_between_sibling_frames_and_out_of_a_group() {
        let mut app = app();
        let text = ItemId(
            app.run("frame.create", json!({"rect": [0, 0, 100, 100], "content": "text", "text": "Text", "caret": false})).unwrap()["id"]
                .as_u64()
                .unwrap(),
        );
        let image = frame(&mut app);
        let image_file = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
        let png = designcraft_render::Rendered { width: 2, height: 2, pixels: vec![255; 16] }.to_png();
        std::fs::write(image_file.path(), png).unwrap();
        app.run("file.place", json!({"path": image_file.path(), "frame": image.0, "embed": true})).unwrap();
        assert!(app.session.active().unwrap().doc.item(image).unwrap().graphic().is_some());
        name(&mut app, text, "Text");
        name(&mut app, image, "Image");
        let mut h = open(app);
        // Move above the image first, then below it: neither direction is a no-op.
        let at = center(&h, "Text");
        let row = rect_of(&h, "Image");
        drag(&mut h, at, egui::pos2(row.center().x, row.top() + 1.0));
        assert_eq!(doc(&h).spreads[0].items.iter().map(|i| i.id).collect::<Vec<_>>(), [image, text]);
        let at = center(&h, "Text");
        let row = rect_of(&h, "Image");
        drag(&mut h, at, egui::pos2(row.center().x, row.bottom() - 1.0));
        assert_eq!(doc(&h).spreads[0].items.iter().map(|i| i.id).collect::<Vec<_>>(), [text, image]);

        let group = ItemId(h.state_mut().run("object.group", json!({"ids": [text.0, image.0]})).unwrap()["id"].as_u64().unwrap());
        name(h.state_mut(), group, "Pair");
        h.state_mut().run("selection.set", json!({"ids": [text.0]})).unwrap();
        steps(&mut h, 3);
        let at = center(&h, "Expand Pair");
        click_at(&mut h, at);
        let before = doc(&h).clone();
        let at = center(&h, "Text");
        let row = rect_of(&h, "Pair");
        drag(&mut h, at, egui::pos2(row.center().x, row.top() + 1.0));
        assert_eq!(doc(&h).spreads[0].items.iter().map(|i| i.id).collect::<Vec<_>>(), [group, text]);
        assert_eq!(doc(&h).item(group).unwrap().children().iter().map(|i| i.id).collect::<Vec<_>>(), [image]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(doc(&h), &before);
        h.state_mut().run("edit.redo", json!({})).unwrap();
        assert_eq!(doc(&h).find(text).unwrap().path.len(), 1);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        steps(&mut h, 3);
        let at = center(&h, "Text");
        let row = rect_of(&h, "Text");
        // At the end of the expanded group, the outdent chooses the layer as the destination parent.
        drag(&mut h, at, egui::pos2(row.left() + 20.0, row.bottom() - 1.0));
        assert_eq!(doc(&h).spreads[0].items.iter().map(|i| i.id).collect::<Vec<_>>(), [text, group]);
        assert_eq!(doc(&h).item(group).unwrap().children().iter().map(|i| i.id).collect::<Vec<_>>(), [image]);
    }

    #[test]
    fn dragging_group_into_and_out_of_another_group() {
        let mut app = app();
        let src_text = ItemId(
            app.run("frame.create", json!({"rect": [10, 20, 90, 70], "content": "text", "text": "Inner text", "caret": false})).unwrap()["id"]
                .as_u64()
                .unwrap(),
        );
        let src_rect = frame(&mut app);
        let src = ItemId(app.run("object.group", json!({"ids": [src_text.0, src_rect.0]})).unwrap()["id"].as_u64().unwrap());
        app.run("transform.rotate", json!({"ids": [src.0], "angle": 15})).unwrap();
        name(&mut app, src, "Source");
        name(&mut app, src_text, "Source Text");
        name(&mut app, src_rect, "Source Rect");

        let dst_a = frame(&mut app);
        let dst_b = frame(&mut app);
        let dst = ItemId(app.run("object.group", json!({"ids": [dst_a.0, dst_b.0]})).unwrap()["id"].as_u64().unwrap());
        app.run("transform.rotate", json!({"ids": [dst.0], "angle": -20})).unwrap();
        app.run("transform.move", json!({"ids": [dst.0], "dx": 40, "dy": 18})).unwrap();
        name(&mut app, dst, "Dest");
        name(&mut app, dst_a, "Dest A");
        name(&mut app, dst_b, "Dest B");
        app.run("selection.set", json!({"ids": []})).unwrap();

        let world_of = |h: &Window, id: ItemId| {
            let d = doc(h);
            let loc = d.find(id).unwrap();
            d.parent_xf(&loc) * d.item(id).unwrap().xf
        };
        let approx_xf = |a: designcraft_geom::Affine, b: designcraft_geom::Affine| {
            a.as_coeffs().iter().zip(b.as_coeffs().iter()).all(|(x, y)| (x - y).abs() < 1e-9)
        };

        let mut h = open(app);
        let src_text_world = world_of(&h, src_text);
        let src_rect_world = world_of(&h, src_rect);

        // 1. Reorder at the same hierarchical level (top edge of Dest keeps Source top-level).
        let from = center(&h, "Source");
        let dst_row = rect_of(&h, "Dest");
        drag(&mut h, from, egui::pos2(dst_row.center().x, dst_row.top() + 1.0));
        assert_eq!(doc(&h).spreads[0].items.iter().map(|i| i.id).collect::<Vec<_>>(), [dst, src]);

        // 2. Drag Source onto collapsed Dest's center: Source nests at the top of Dest and Dest expands.
        let before_nest = doc(&h).clone();
        let from = center(&h, "Source");
        let to = center(&h, "Dest");
        drag(&mut h, from, to);
        assert_eq!(doc(&h).spreads[0].items.iter().map(|i| i.id).collect::<Vec<_>>(), [dst]);
        assert_eq!(doc(&h).item(dst).unwrap().children().iter().map(|i| i.id).collect::<Vec<_>>(), [dst_a, dst_b, src]);
        assert_eq!(doc(&h).item(src).unwrap().children().iter().map(|i| i.id).collect::<Vec<_>>(), [src_text, src_rect]);
        assert!(approx_xf(world_of(&h, src_text), src_text_world), "nested text frame keeps spread transform");
        assert!(approx_xf(world_of(&h, src_rect), src_rect_world), "nested rect keeps spread transform");
        assert!(shows(&h, "Dest B"), "dropping into a collapsed group expands it");

        // Undo returns Source to top level in one step.
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(doc(&h), &before_nest);
        steps(&mut h, 3);

        // 3. With both Source and Dest expanded, drag Source between Dest B and Dest A (issue #3853 steps).
        let expand_src = center(&h, "Expand Source");
        click_at(&mut h, expand_src);
        assert!(shows(&h, "Source Text"));
        let from = center(&h, "Source");
        let dest_a_row = rect_of(&h, "Dest A");
        drag(&mut h, from, egui::pos2(dest_a_row.center().x, dest_a_row.top() + 1.0));
        assert_eq!(doc(&h).spreads[0].items.iter().map(|i| i.id).collect::<Vec<_>>(), [dst]);
        assert_eq!(doc(&h).item(dst).unwrap().children().iter().map(|i| i.id).collect::<Vec<_>>(), [dst_a, src, dst_b]);
        assert!(approx_xf(world_of(&h, src_text), src_text_world));

        // 4. Drag Dest into its own nested child Source: refused, hierarchy stays intact.
        let before_cycle = doc(&h).clone();
        let from = center(&h, "Dest");
        let to = center(&h, "Source");
        drag(&mut h, from, to);
        assert_eq!(doc(&h), &before_cycle);

        // 5. Drag Source back out of Dest above Dest: returns to top level with children and transforms intact.
        let from = center(&h, "Source");
        let dst_row = rect_of(&h, "Dest");
        drag(&mut h, from, egui::pos2(dst_row.center().x, dst_row.top() + 1.0));
        assert_eq!(doc(&h).spreads[0].items.iter().map(|i| i.id).collect::<Vec<_>>(), [dst, src]);
        assert_eq!(doc(&h).item(dst).unwrap().children().iter().map(|i| i.id).collect::<Vec<_>>(), [dst_a, dst_b]);
        assert_eq!(doc(&h).item(src).unwrap().children().iter().map(|i| i.id).collect::<Vec<_>>(), [src_text, src_rect]);
        assert!(approx_xf(world_of(&h, src_text), src_text_world));
        assert!(approx_xf(world_of(&h, src_rect), src_rect_world));
    }

    #[test]
    fn mixed_parent_drag_keeps_unmoved_selected_row_at_indicated_gap() {
        let mut app = app();
        let child_bot = frame(&mut app);
        let child_top = frame(&mut app);
        let group = ItemId(app.run("object.group", json!({"ids": [child_bot.0, child_top.0]})).unwrap()["id"].as_u64().unwrap());
        let top = frame(&mut app);
        name(&mut app, group, "Group");
        name(&mut app, child_top, "Child Top");
        name(&mut app, child_bot, "Child Bot");
        name(&mut app, top, "Top");
        app.run("selection.set", json!({"ids": [top.0, child_top.0]})).unwrap();

        let mut h = open(app);
        let expand_group = center(&h, "Expand Group");
        click_at(&mut h, expand_group);
        assert!(shows(&h, "Child Top") && shows(&h, "Child Bot"));
        let before = doc(&h).clone();

        // With both Top and Child Top selected, dragging Top just above Child Top leaves Child Top
        // in place and puts Top above it (frontmost in the group, last back-to-front).
        let from = center(&h, "Top");
        let child_top_row = rect_of(&h, "Child Top");
        drag(&mut h, from, egui::pos2(child_top_row.center().x, child_top_row.top() + 1.0));
        assert_eq!(doc(&h).item(group).unwrap().children().iter().map(|i| i.id).collect::<Vec<_>>(), [child_bot, child_top, top]);

        // Undo and drag Top just below Child Top: Top lands between Child Bot and Child Top.
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(doc(&h), &before);
        h.state_mut().run("selection.set", json!({"ids": [top.0, child_top.0]})).unwrap();
        steps(&mut h, 3);
        let from = center(&h, "Top");
        let child_top_row = rect_of(&h, "Child Top");
        drag(&mut h, from, egui::pos2(child_top_row.center().x, child_top_row.bottom() - 1.0));
        assert_eq!(doc(&h).item(group).unwrap().children().iter().map(|i| i.id).collect::<Vec<_>>(), [child_bot, top, child_top]);
    }

    #[test]
    fn dragging_an_object_row_below_another_moves_it_behind_it_on_that_layer() {
        let (mut h, a, x, _, l1) = objects_on_two_layers();
        let a_row = rect_of(&h, "A");
        let at = center(&h, "X");
        drag(&mut h, at, egui::pos2(a_row.center().x, a_row.bottom() - 1.0));
        assert_eq!(layer_of(&h, x), l1);
        let order: Vec<ItemId> = doc(&h).spreads[0].items.iter().map(|i| i.id).collect();
        assert_eq!(order, [x, a], "X is behind A");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_ne!(layer_of(&h, x), l1, "one undo step");
    }

    #[test]
    fn dragging_an_object_row_onto_a_locked_layer_requires_cmd_at_release() {
        let (mut h, a, x, art, l1) = objects_on_two_layers();
        h.state_mut().run("layer.set", json!({"id": l1.0, "locked": true})).unwrap();
        steps(&mut h, 3);

        let a_row = rect_of(&h, "A");
        let at = center(&h, "X");
        drag(&mut h, at, egui::pos2(a_row.center().x, a_row.bottom() - 1.0));
        assert_eq!(layer_of(&h, x), art, "without Cmd the locked layer refuses the row");

        let a_row = rect_of(&h, "A");
        let at = center(&h, "X");
        // The helper releases Cmd in the frame immediately after the pointer release.
        drag_with(&mut h, at, egui::pos2(a_row.center().x, a_row.bottom() - 1.0), Modifiers::COMMAND);
        assert_eq!(layer_of(&h, x), l1, "Cmd at release forces the row onto the locked layer");
        let order: Vec<ItemId> = doc(&h).spreads[0].items.iter().map(|i| i.id).collect();
        assert_eq!(order, [x, a], "X is behind A");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(layer_of(&h, x), art, "one Undo returns X to its original layer");
    }

    fn send_row_to_back(h: &mut Window) {
        let modifiers = Modifiers::COMMAND | Modifiers::SHIFT;
        let key = |pressed| Event::Key { key: Key::OpenBracket, physical_key: None, pressed, repeat: false, modifiers };
        h.input_mut().events.extend([Event::ModifiersChanged(modifiers), key(true)]);
        steps(h, 1);
        event(h, key(false));
        event(h, Event::ModifiersChanged(Modifiers::NONE));
        steps(h, 3);
    }

    #[test]
    fn stacking_key_moves_the_focused_object_row_onto_a_locked_layer() {
        let (mut h, a, x, art, l1) = objects_on_two_layers();
        h.state_mut().run("layer.set", json!({"id": l1.0, "locked": true})).unwrap();
        steps(&mut h, 3);
        let at = center(&h, "X");
        click_at(&mut h, at);
        assert_eq!(layer_of(&h, x), art);

        send_row_to_back(&mut h);

        assert_eq!(layer_of(&h, x), l1, "the focused row takes the stacking chord with Cmd held");
        let order: Vec<ItemId> = doc(&h).spreads[0].items.iter().map(|i| i.id).collect();
        assert_eq!(order, [x, a], "the chord sends X behind A");
    }

    #[test]
    fn a_deferred_row_drop_and_stacking_key_keep_their_own_modifiers() {
        let (mut h, _, x, art, l1) = objects_on_two_layers();
        let y = frame(h.state_mut());
        name(h.state_mut(), y, "Y");
        h.state_mut().run("layer.set", json!({"id": l1.0, "locked": true})).unwrap();
        steps(&mut h, 3);
        let at = center(&h, "X");
        click_at(&mut h, at);
        let art_order = |h: &Window| doc(h).spreads[0].items.iter().filter(|item| item.layer == art).map(|item| item.id).collect::<Vec<_>>();
        let before = art_order(&h);
        let y_row = rect_of(&h, "Y");
        let to = egui::pos2(y_row.center().x, if at.y < y_row.top() { y_row.bottom() - 1.0 } else { y_row.top() + 1.0 });
        event(&mut h, Event::PointerMoved(at));
        steps(&mut h, 2);
        event(&mut h, button(at, PointerButton::Primary, true, Modifiers::NONE));
        steps(&mut h, 1);
        for k in 1..=8 {
            event(&mut h, Event::PointerMoved(at.lerp(to, k as f32 / 8.0)));
        }
        steps(&mut h, 2);
        event(&mut h, button(to, PointerButton::Primary, false, Modifiers::NONE));
        assert_eq!(art_order(&h), before, "the release has not delivered the row drop yet");

        // The chord targets X too, but arrives in the pass that delivers its modifier-free drop.
        send_row_to_back(&mut h);

        assert_eq!(layer_of(&h, x), l1, "the keyboard reorder uses its own held Cmd");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(art_order(&h), before.iter().rev().copied().collect::<Vec<_>>(), "the pointer reorder landed before the keyboard move");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(art_order(&h), before, "the second Undo restores the original order");
    }

    #[test]
    fn a_filled_selection_square_drags_the_selection_to_another_layer() {
        let (mut h, a, x, art, l1) = objects_on_two_layers();
        h.state_mut().run("selection.set", json!({"ids": [a.0]})).unwrap();
        steps(&mut h, 3);
        let square = h.get_by_label("Select; drag to move the selection to another layer").rect().center();
        let at = center(&h, "Art");
        drag(&mut h, square, at);
        assert_eq!(layer_of(&h, a), art);
        assert_eq!(layer_of(&h, x), art);
        assert_ne!(layer_of(&h, a), l1);
    }

    #[test]
    fn a_locked_layer_takes_the_selection_only_with_cmd() {
        let (mut h, a, _, art, l1) = objects_on_two_layers();
        h.state_mut().run("layer.set", json!({"id": art.0, "locked": true})).unwrap();
        h.state_mut().run("selection.set", json!({"ids": [a.0]})).unwrap();
        steps(&mut h, 3);
        let square = h.get_by_label("Select; drag to move the selection to another layer").rect().center();
        let at = center(&h, "Art");
        drag(&mut h, square, at);
        assert_eq!(layer_of(&h, a), l1, "a locked layer refuses the drop");
        let square = h.get_by_label("Select; drag to move the selection to another layer").rect().center();
        let at = center(&h, "Art");
        drag_with(&mut h, square, at, Modifiers::COMMAND);
        assert_eq!(layer_of(&h, a), art, "Cmd forces it");
    }

    #[test]
    fn cmd_pressed_after_releasing_the_selection_does_not_force_a_locked_layer_drop() {
        let (mut h, a, _, art, l1) = objects_on_two_layers();
        h.state_mut().run("layer.set", json!({"id": art.0, "locked": true})).unwrap();
        h.state_mut().run("selection.set", json!({"ids": [a.0]})).unwrap();
        steps(&mut h, 3);
        let square = h.get_by_label("Select; drag to move the selection to another layer").rect().center();
        let at = center(&h, "Art");
        event(&mut h, Event::PointerMoved(square));
        steps(&mut h, 2);
        event(&mut h, button(square, PointerButton::Primary, true, Modifiers::NONE));
        steps(&mut h, 1);
        for k in 1..=8 {
            event(&mut h, Event::PointerMoved(square.lerp(at, k as f32 / 8.0)));
        }
        steps(&mut h, 2);
        // Cmd arrives after the release, but in the same frame and is still held in the delivery frame.
        h.input_mut().events.extend([button(at, PointerButton::Primary, false, Modifiers::NONE), Event::ModifiersChanged(Modifiers::COMMAND)]);
        steps(&mut h, 1);
        event(&mut h, Event::ModifiersChanged(Modifiers::COMMAND));
        steps(&mut h, 3);
        assert_eq!(layer_of(&h, a), l1, "Cmd must be held at release to force the drop");
    }

    #[test]
    fn selecting_an_object_opens_its_layer_in_the_panel() {
        let mut app = app();
        let id = frame(&mut app);
        // A new layer becomes the active one: the first layer's row starts closed.
        app.run("layer.new", json!({})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = open(app);
        assert!(!shows(&h, "Collapse Layer 1"), "closed while nothing on it is selected");
        h.state_mut().run("selection.set", json!({"ids": [id.0]})).unwrap();
        steps(&mut h, 3);
        assert!(shows(&h, "Collapse Layer 1"), "selecting the object opens its layer");
        // Closed again by hand, it stays closed while the selection stays the same.
        let at = center(&h, "Collapse Layer 1");
        click_at(&mut h, at);
        assert!(shows(&h, "Expand Layer 1"));
        steps(&mut h, 3);
        assert!(shows(&h, "Expand Layer 1"));
    }

    /// The text field of the rename in place, once it is open.
    fn renaming(h: &Window) -> bool {
        editor_field(h).is_some()
    }

    /// The open name field. The framework keeps a hidden node of the same role beside it, so the visible one is taken.
    fn editor_field(h: &Window) -> Option<egui_kittest::Node<'_>> {
        h.query_all_by_role(egui::accesskit::Role::TextInput).find(|node| !node.accesskit_node().is_hidden())
    }

    fn rename_target() -> (Window, ItemId) {
        let mut app = app();
        let id = frame(&mut app);
        app.run("selection.set", json!({"ids": []})).unwrap();
        let h = open(app);
        // The layer is the active one and open; the object is the only row under it.
        assert!(shows(&h, "<rectangle>"));
        (h, id)
    }

    /// Opens the rename of the object row at `row` as a person does: a click on an unselected row selects it, and a
    /// click on the selected one, with no second click after it, renames it.
    fn start_rename(h: &mut Window, row: egui::Pos2) {
        click_at(h, row);
        steps(h, 12);
        if !renaming(h) {
            click_at(h, row);
            steps(h, 12);
        }
    }

    fn press_key(h: &mut Window, key: Key) {
        event(h, Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
        event(h, Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
        steps(h, 3);
    }

    /// As InDesign's: a slow double-click on an object's row renames it; a quick one does not.
    #[test]
    fn a_slow_double_click_renames_an_object_and_a_quick_one_does_not() {
        let (mut h, id) = rename_target();
        let row = center(&h, "<rectangle>");
        double_click(&mut h, row);
        assert_eq!(h.state().session.active().unwrap().selection.items, vec![id]);
        assert!(!renaming(&h), "a double-click doesn't rename");
        steps(&mut h, 12);
        click_at(&mut h, row);
        steps(&mut h, 12);
        assert!(renaming(&h), "a slow double-click renames");
    }

    #[test]
    fn a_row_renames_in_place_and_escape_or_an_unedited_label_leave_the_name() {
        let (mut h, id) = rename_target();
        let row = center(&h, "<rectangle>");
        let object_name = |h: &Window| doc(h).item(id).unwrap().name.clone();
        // Enter on the automatic label as it was opened keeps the object following it.
        start_rename(&mut h, row);
        assert!(renaming(&h));
        press_key(&mut h, Key::Enter);
        assert!(!renaming(&h) && object_name(&h).is_empty(), "an unedited label is not a name");
        // Typed over, Enter names it.
        start_rename(&mut h, row);
        editor_field(&h).expect("the name field is open").type_text("Hero bottle");
        steps(&mut h, 2);
        press_key(&mut h, Key::Enter);
        assert_eq!(object_name(&h), "Hero bottle");
        // Escape leaves the name as it was.
        let row = center(&h, "Hero bottle");
        start_rename(&mut h, row);
        editor_field(&h).expect("the name field is open").type_text("Oops");
        press_key(&mut h, Key::Escape);
        assert_eq!(object_name(&h), "Hero bottle");
    }

    #[test]
    fn double_clicking_a_layer_opens_its_options() {
        let (app, _, _) = two_layers();
        let mut h = open(app);
        let at = center(&h, "Art");
        double_click(&mut h, at);
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("layerSettings"));
    }

    #[test]
    fn a_layer_rows_menu_runs_the_layer_commands_and_an_object_row_has_none() {
        let (app, _, _) = two_layers();
        let mut h = open(app);
        let at = center(&h, "Art");
        click_with(&mut h, at, PointerButton::Secondary);
        assert!(shows(&h, "Duplicate Layer \"Art\""));
        assert!(shows(&h, "Delete Unused Layers"));
        assert!(!shows(&h, "Merge into Active Layer"), "Art is the active layer");
        let at = center(&h, "Duplicate Layer \"Art\"");
        click_at(&mut h, at);
        assert_eq!(layer_names(&h), ["Art copy", "Art", "Layer 1"]);
        // A right-click on an object row asks for no layer menu.
        let at = center(&h, "Layer 1");
        click_at(&mut h, at);
        let at = center(&h, "A");
        click_with(&mut h, at, PointerButton::Secondary);
        assert!(!shows(&h, "Delete Unused Layers"));
    }

    #[test]
    fn a_right_click_on_another_layer_leaves_the_active_layer_and_offers_merge_into_it() {
        let (app, art, a) = two_layers();
        let mut h = open(app);
        let at = center(&h, "Layer 1");
        click_with(&mut h, at, PointerButton::Secondary);
        assert_eq!(h.state().session.active().unwrap().active_layer, art, "a right-click doesn't activate its layer");
        let at = center(&h, "Merge into Active Layer");
        click_at(&mut h, at);
        assert_eq!(layer_names(&h), ["Art"]);
        assert_eq!(layer_of(&h, a), art, "Layer 1's object moved into the active layer");
    }
}
