//! Layers panel: expandable layer rows listing the current spread's objects topmost first
//! (`<rectangle>`, `<first words…>` for text frames; groups expand to their members), with eye /
//! lock columns per layer and per object and a selection square in the layer colour. Drag a
//! layer row to reorder layers, an object row to restack it or move it to another layer (group
//! members can also be dragged out to the layer), and a filled selection square onto another layer to move
//! the selection there. A selected row drags the selected objects that share its parent (for a
//! top-level row, those on its layer). Locked and hidden layers take drops only with Cmd/Ctrl
//! held.
//!
//! The rows, drags, renames and scrolling are the shared panel's (`craft_layers`); [`tree`] is the document as it reads
//! it, and its events run the engine commands below.

mod square;
mod tree;

use std::cell::RefCell;
use std::collections::HashMap;

use craft_behavior::{Selection, SelectionChange};
use craft_layers::ui::panel::{
    CellMenu, EyeAlt, Groups, LayerColumn, LayerDrop, LayerMove, LayerPosition, LayerToggle, LayersDrag, LayersEvent, LayersFooter, LayersPanel,
    RenameOn,
};
use craft_layers::ui::tree::LayerTree as _;
use craft_ui_panels::sections::{FooterAction, FooterBar};
use craft_ui_widgets::contract::{DragScope, Entry, Props as _, Show as _, Tracked};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::list::{ThumbSize, ToggleCell, TreeLeaves};
use craft_ui_widgets::menu::MenuRow;
use craft_ui_widgets::primitives::{ContentPainterCx, IconSpec, PaintShape, StrokeWidth};
use craft_ui_widgets::runtime::{drag::drop_modifiers, env::Label};
use craft_ui_widgets::style::{DataColor, TypeRole};
use designcraft_doc::{Content, Document, Item, ItemId, LayerId, SpreadRef};
use egui::{Color32, CornerRadius, Rect, Response, Ui};
use serde_json::{Value, json};

use self::square::{DragSelection, SelectionSquare};
use self::tree::{LayerKey, LayersModel};
use crate::DesignApp;
use crate::list_select::{self, DocKey, LayerPick, ListSelection, NameSelect};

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

type Command = (&'static str, Value);

/// What the panel keeps between passes, for each document.
#[derive(Default)]
pub(crate) struct LayersView {
    model: Option<Tracked<LayersModel>>,
    /// The document `model` shows.
    shown: Option<DocKey>,
    docs: HashMap<DocKey, DocView>,
    /// The rows' list and where it last showed: an Alt+Cmd press there arms select-by-name.
    list: Option<(egui::Id, Rect)>,
}

#[derive(Default)]
struct DocView {
    open: HashMap<LayerKey, bool>,
    /// The object selection the panel last revealed, so a selection scrolls into view once.
    revealed: Vec<ItemId>,
    /// The lead of a new object selection still has to scroll into view.
    reveal: bool,
}

impl LayersView {
    /// Forgets the documents `live` no longer lists.
    pub(crate) fn retain_docs(&mut self, live: &[DocKey]) {
        self.docs.retain(|doc, _| live.contains(doc));
        if self.shown.is_some_and(|doc| !live.contains(&doc)) {
            self.model = None;
        }
    }
}

/// Brings the model up to date with the active document; `None` without one.
fn update(app: &mut DesignApp) -> Option<DocKey> {
    let fallback = |parents: bool| if parents { SpreadRef::Parent(0) } else { SpreadRef::Doc(0) };
    let shown = crate::canvas::current_spread_page(app).map(|(spread, _)| spread);
    let st = app.session.active()?;
    let (key, active, selected) = ((st.uid, st.identity_epoch), st.active_layer, &st.selection.items);
    let spread = shown.unwrap_or(fallback(st.editing_parents));
    let view = app.layers_view.docs.entry(key).or_default();
    // A new selection opens its layers and scrolls into view, once.
    if view.revealed != *selected {
        for layer in selected.iter().filter_map(|id| st.doc.item(*id)).map(|item| item.layer) {
            if !view.open.get(&LayerKey::Layer(layer)).copied().unwrap_or(layer == active) {
                view.open.insert(LayerKey::Layer(layer), true);
            }
        }
        view.revealed.clone_from(selected);
        view.reveal = true;
    }
    // Picked layer rows stay shown until the object selection they were picked over or the active layer changes (a new
    // layer, Undo), so Delete Layer never takes rows the user no longer sees as the target.
    let lists = &mut app.ui.lists;
    let picked = lists.layers.of(key);
    if !picked.is_empty() {
        let over: Vec<u64> = selected.iter().map(|id| id.0).collect();
        if !lists.layer_picks.entry(key).or_default().holds(&over, active) {
            picked.clear();
        }
    }
    picked.settle(|id| st.doc.layer(*id).is_some());
    let last = app.layers_view.model.as_deref();
    let word = crate::i18n::tr(&app.ui.language, "Nonprinting");
    if !last.is_some_and(|last| last.nonprinting_word == word && last.shows(&st.doc, spread, active, selected, picked.keys(), &view.open)) {
        let mut model = LayersModel::new(last, st.doc.clone(), spread, active, selected.clone(), picked.keys().to_vec(), view.open.clone());
        model.nonprinting_word = word.to_owned();
        match &mut app.layers_view.model {
            Some(held) => **held = model,
            none => *none = Some(Tracked::new(model)),
        }
    }
    app.layers_view.shown = Some(key);
    Some(key)
}

/// The panel: the shared Layers panel over [`LayersModel`], with DesignCraft's selection squares, menu and footer.
pub fn show(app: &mut DesignApp, ui: &mut Ui) {
    let Some(key) = update(app) else { return };
    let (list, rect) = app.layers_view.list.unwrap_or((egui::Id::NULL, Rect::NOTHING));
    let mut names = NameSelect::load(ui.ctx(), list, &app.ui.language);
    let held = names.before(ui, rect, list);
    let clicked = RefCell::new(Vec::new());
    let out = {
        let commands = &clicked;
        let app: &DesignApp = app;
        let Some(model) = &app.layers_view.model else { return };
        let picked = &app.ui.lists.layers;
        let tr = |text: &str| crate::i18n::tr(&app.ui.language, text).to_owned();
        let [hide, show, lock, unlock] = ["Hide", "Show", "Lock", "Unlock"].map(tr);
        let ctx = ui.ctx().clone();
        let mut panel = LayersPanel::new(model)
            .filter_bar(false)
            .blend_rows(false)
            .thumbnail_size(ThumbSize::None)
            .tree_leaves(TreeLeaves::Aligned)
            .lock_column(true)
            .hidden_eye_box(false)
            .cell_menu(CellMenu::Row)
            .eye_alt(EyeAlt::Host)
            .rename_on(RenameOn::SlowClick)
            .drag_scope(DragScope::Siblings)
            .drag_copies(false)
            // A right-click opens the row's menu and picks nothing: a pick activates its layer, and the menu of a row that
            // isn't the active layer offers Merge into Active Layer.
            .primary_picks(true)
            .select_all(true)
            .type_ahead(names.armed())
            .document(key)
            .row(|at, row| {
                let id = *at.key.layer();
                let (filled, layer) = (model.is_marked(id), id.is_layer());
                let color = at.info.color.unwrap_or(DataColor::new(Color32::TRANSPARENT));
                let hint = tr(if layer && filled { "Select; drag to move the selection to another layer" } else { "Select" });
                let square = SelectionSquare::new(hint.clone(), color, filled, (layer && filled).then(|| Label::from(tr("Move Selection Here"))));
                // The eye cell of a hidden row and the lock cell of an unlocked one are empty. The tooltips say what a
                // click does.
                let eye_tip = if at.info.visible { &hide } else { &show };
                let lock_tip = if at.info.locks.all { &unlock } else { &lock };
                // The panel's filled lock tells a full lock from a partial one, which DesignCraft doesn't have.
                let lock_face = ToggleCell::lock(LayerColumn::Lock.key(), true).face;
                let lock_cell = |mut cell: ToggleCell| {
                    cell.face = lock_face;
                    cell.empty_off().tooltip(lock_tip.clone())
                };
                let row = row
                    .change_toggle(LayerColumn::Visibility.key(), |cell| cell.tooltip(eye_tip.clone()))
                    .change_toggle(LayerColumn::Lock.key(), lock_cell);
                let row = if layer {
                    row.strong(true).lead_painter(move |cx: &ContentPainterCx<'_>, slot: Rect| color_chip(cx, slot, color))
                } else {
                    row.no_icon()
                };
                let row = row.trailing_field(square.tooltip(hint), move |response: Response| {
                    if craft_ui_widgets::contract::clicked(&response) {
                        let mods = craft_ui_widgets::runtime::pointer::mods(&response.ctx);
                        commands.borrow_mut().push(square_command(model, id, mods.shift || mods.cmd));
                    }
                });
                if id != LayerKey::Layer(model.active) {
                    return row;
                }
                row.highlight(!model.selected.is_empty()).trailing_icon(IconSpec::svg(crate::icons::id("tool-pen")), tr("Active Layer"))
            })
            .takes_drop::<DragSelection>(move |_, row, at| {
                at == LayerPosition::Into && model.layer_of(*row).is_some_and(|layer| model.takes(layer, drop_modifiers(&ctx)))
            })
            .row_menu(|target| {
                let entries = menu_entries(app, model, picked, target.row.as_ref().map(|row| *row.layer()));
                let row = |entry: &MenuEntry| match entry {
                    MenuEntry::Rule => Entry::separator(),
                    MenuEntry::Item(label, _) | MenuEntry::SelectByName(label) => Entry::new(entry.key(), label.clone()),
                };
                entries.iter().map(|entry| MenuRow::Entry(row(entry))).collect()
            })
            .footer(LayersFooter::Host(Box::new(|ui| {
                names.caption(ui);
                commands.borrow_mut().extend(footer(app, model, picked, ui));
            })));
        if app.layers_view.docs.get(&key).is_some_and(|view| view.reveal)
            && let Some(row) = model.rows.last().copied().filter(|row| !row.is_layer())
        {
            panel = panel.reveal(row, Groups::Keep);
        }
        panel.show(ui)
    };
    // Only the pass's real run says where the rows are.
    if out.requests_taken {
        app.layers_view.list = Some((out.list, out.list_rect));
        if let Some(view) = app.layers_view.docs.get_mut(&key) {
            view.reveal = false;
        }
    }
    // The press that arms select-by-name, and the Escape that ends it, change nothing.
    if !held {
        let mut commands = clicked.into_inner();
        commands.extend(app.layers_view.model.as_deref().into_iter().flat_map(|model| toggle_commands(model, &out.events)));
        run(app, commands);
        for event in out.events {
            // Each event acts on what the ones before it left: Enter can arrive in the pass of the click that selects.
            update(app);
            let commands = apply(app, ui.ctx(), key, event, &mut names, out.list);
            run(app, commands);
        }
    }
    names.keep(ui.ctx());
}

fn run(app: &mut DesignApp, commands: Vec<Command>) {
    for (id, params) in commands {
        // A refusal (deleting every layer) says why on the status line.
        if let Err(e) = app.run(id, params) {
            app.status_error(crate::i18n::tr(&app.ui.language, "Layers"), e);
        }
    }
}

/// The layer's colour before its name.
fn color_chip(cx: &ContentPainterCx<'_>, slot: Rect, color: DataColor) {
    let chip = Rect::from_center_size(slot.center(), egui::vec2(cx.stroke_width(StrokeWidth::Heavy), slot.width()));
    cx.with_draw(|draw| draw.data_fill(&PaintShape::Rect(chip, CornerRadius::ZERO), color));
}

/// What `event` changes in the panel's own state, and the command it runs.
fn apply(
    app: &mut DesignApp,
    ctx: &egui::Context,
    key: DocKey,
    event: LayersEvent<LayerKey>,
    names: &mut NameSelect,
    list: egui::Id,
) -> Vec<Command> {
    let Some(model) = app.layers_view.model.as_deref().cloned() else { return Vec::new() };
    match event {
        LayersEvent::Select(select) => select_rows(app, &model, key, select.change).into_iter().collect(),
        LayersEvent::Open(change) => {
            let open = &mut app.layers_view.docs.entry(key).or_default().open;
            if change.all {
                open.extend(model.groups().map(|row| (row, change.open)));
            } else {
                open.insert(change.key, change.open);
            }
            Vec::new()
        }
        LayersEvent::Rename { row, text, .. } => {
            // The panel gives the name as typed. An unnamed object whose label comes back unchanged stays unnamed.
            let name = text.trim();
            let unedited = model.info(row.layer()).rename_draft.is_some_and(|draft| draft.trim() == name);
            let renamed = row.layer().object().filter(|id| !unedited && model.doc.item(*id).is_some_and(|item| item.name != name));
            renamed.map(|id| ("object.rename", json!({"id": id.0, "name": name}))).into_iter().collect()
        }
        // Enter or a double click; Shift or Cmd only select, and Enter on several rows has no one layer to open.
        LayersEvent::Activate { row, .. } if row.layer().is_layer() && list_select::applies(ctx) => {
            if model.rows.iter().filter(|row| row.is_layer()).count() > 1 {
                let status = list_select::select_one_to_apply(ctx, &app.ui.language);
                app.status(&status);
                return Vec::new();
            }
            row.layer().layer().map(|id| ("app.layerOptionsDialog", json!({"id": id.0}))).into_iter().collect()
        }
        LayersEvent::Drop(edit) => match edit.value() {
            Some(LayerDrop::Layers(mv)) => drop_command(&model, mv).into_iter().collect(),
            _ => Vec::new(),
        },
        LayersEvent::HostDrop { payload, target, .. } if payload.get::<DragSelection>().is_some() => {
            let ids = model.selected_tops();
            let Some(layer) = model.layer_of(target) else { return Vec::new() };
            let moves = ids.iter().any(|id| model.doc.item(*id).is_some_and(|item| item.layer != layer));
            let ids: Vec<u64> = ids.iter().map(|id| id.0).collect();
            moves.then(|| ("object.setLayer", json!({"layer": layer.0, "ids": ids}))).into_iter().collect()
        }
        LayersEvent::Menu { target, command, .. } => {
            let entries = menu_entries(app, &model, &app.ui.lists.layers, target.row.as_ref().map(|row| *row.layer()));
            match entries.into_iter().find(|entry| entry.key() == command) {
                Some(MenuEntry::Item(_, command)) => vec![command],
                Some(MenuEntry::SelectByName(_)) => {
                    names.arm(ctx, list);
                    Vec::new()
                }
                _ => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
}

/// Selects what `change` leaves, kept to one kind of row, the lead's: layer rows activate the lead's layer and leave the
/// object selection alone, object rows select their objects.
fn select_rows(app: &mut DesignApp, model: &LayersModel, key: DocKey, change: SelectionChange<LayerKey>) -> Option<Command> {
    let mut rows = model.rows.clone();
    let toggled = if let SelectionChange::Toggle(row) = &change { Some(*row) } else { None };
    match change {
        SelectionChange::Set(all) => rows = all,
        SelectionChange::Toggle(row) if rows.contains(&row) => rows.retain(|other| *other != row),
        SelectionChange::Toggle(row) => rows.push(row),
        _ => rows.clear(),
    }
    if let Some(lead) = toggled.or(rows.last().copied()) {
        rows.retain(|row| row.is_layer() == lead.is_layer());
    }
    let layers: Vec<LayerId> = rows.iter().filter_map(|row| row.layer()).collect();
    let picked = app.ui.lists.layers.of(key);
    *picked.bound() = Selection::new(layers.clone(), layers.last().copied(), layers.first().copied());
    picked.settle(|id| model.doc.layer(*id).is_some());
    if let Some(active) = layers.last() {
        let over = model.selected.iter().map(|id| id.0).collect();
        app.ui.lists.layer_picks.insert(key, LayerPick { over, active: Some(*active) });
        return Some(("layer.activate", json!({"id": active.0})));
    }
    match toggled {
        // A set would replace the selected members of closed groups by their groups.
        Some(LayerKey::Object(id)) if !model.rows.iter().any(LayerKey::is_layer) => Some(("selection.toggle", json!({"id": id.0}))),
        _ if rows.is_empty() => None,
        _ => Some(("selection.set", json!({"ids": rows.iter().filter_map(|row| row.object()).map(|id| id.0).collect::<Vec<_>>()}))),
    }
}

/// The command a click on the selection square of `row` runs, with `add` for Shift or Cmd/Ctrl held.
fn square_command(model: &LayersModel, row: LayerKey, add: bool) -> Command {
    let mut ids: Vec<u64> =
        if row.is_layer() { model.children(Some(&row)) } else { vec![row] }.iter().filter_map(|row| row.object()).map(|id| id.0).collect();
    ids.reverse();
    ("selection.set", if row.is_layer() { json!({"ids": ids}) } else { json!({"ids": ids, "add": add}) })
}

/// The commands the pass's flipped eye and lock cells run. A sweep that ends in the pass it crosses a row, with a release
/// or with Escape, reports the row twice, and the last report counts. Alt on an eye flips that row alone.
fn toggle_commands(model: &LayersModel, events: &[LayersEvent<LayerKey>]) -> Vec<Command> {
    let mut cells: Vec<(LayerKey, LayerColumn, bool)> = Vec::new();
    for event in events {
        let (rows, column, on) = match event {
            LayersEvent::Toggle(LayerToggle { rows, column, edit, .. }) => (rows.as_slice(), *column, edit.landed().copied()),
            LayersEvent::CellClick { row, column, .. } => (std::slice::from_ref(row), *column, Some(!is_on(model, *row.layer(), *column))),
            _ => continue,
        };
        let Some(on) = on else { continue };
        for row in rows.iter().map(|row| *row.layer()) {
            cells.retain(|cell| (cell.0, cell.1) != (row, column));
            cells.push((row, column, on));
        }
    }
    cells.retain(|(row, column, on)| is_on(model, *row, *column) != *on);
    let command = |(row, column, on): (LayerKey, LayerColumn, bool)| match (row, column == LayerColumn::Visibility) {
        (LayerKey::Layer(id), eye) => ("layer.set", json!({"id": id.0, if eye { "visible" } else { "locked" }: on})),
        (LayerKey::Object(id), true) => ("object.setFlags", json!({"ids": [id.0], "hidden": !on})),
        (LayerKey::Object(id), false) => ("object.setFlags", json!({"ids": [id.0], "locked": on})),
    };
    cells.into_iter().map(command).collect()
}

/// Whether the eye or lock cell of `row` is on.
fn is_on(model: &LayersModel, row: LayerKey, column: LayerColumn) -> bool {
    let info = model.info(&row);
    if column == LayerColumn::Visibility { info.visible } else { info.locks.all }
}

/// The command a drop of rows runs.
fn drop_command(model: &LayersModel, mv: &LayerMove<LayerKey>) -> Option<Command> {
    let layers: Vec<u64> = mv.layers.iter().filter_map(|row| row.layer()).map(|id| id.0).collect();
    if !layers.is_empty() {
        let now = model.children(None);
        let mut order: Vec<LayerKey> = now.iter().copied().filter(|row| !mv.layers.contains(row)).collect();
        let to = order.iter().position(|row| *row == mv.target)? + usize::from(mv.position == LayerPosition::After);
        order.splice(to..to, now.iter().copied().filter(|row| mv.layers.contains(row)));
        // An open layer's own place is also the gap under its rows.
        if order == now {
            return None;
        }
        return Some(("layer.move", json!({"ids": layers, "to": to})));
    }
    // The engine takes objects back to front.
    let ids: Vec<u64> = mv.layers.iter().rev().filter_map(|row| row.object()).map(|id| id.0).collect();
    let mut params = match (mv.position, mv.target) {
        (LayerPosition::Into, LayerKey::Layer(id)) => json!({"layer": id.0, "index": 0}),
        (LayerPosition::Into, group) => json!({"above": model.children(Some(&group)).iter().find(|row| !mv.layers.contains(row))?.object()?.0}),
        (LayerPosition::Before, target) => json!({"above": target.object()?.0}),
        (_, target) => json!({"below": target.object()?.0}),
    };
    params["ids"] = json!(ids);
    let into = if mv.position == LayerPosition::Into { Some(mv.target) } else { model.parent(&mv.target) };
    if model.parent(mv.layers.first()?) != into && model.parent(mv.layers.first()?).is_some_and(|from| !from.is_layer()) {
        params["extract"] = true.into();
    }
    Some(("object.reorder", params))
}

/// A row of the panel's menu.
enum MenuEntry {
    Rule,
    Item(String, Command),
    /// Arms select-by-name.
    SelectByName(String),
}

impl MenuEntry {
    /// The row's id: all its command does, so a menu read again after a change never runs another row's command.
    fn key(&self) -> String {
        match self {
            MenuEntry::Rule => String::new(),
            MenuEntry::Item(_, (id, params)) => format!("{id} {params}"),
            MenuEntry::SelectByName(_) => "selectByName".to_owned(),
        }
    }
}

/// The menu of `row`: a layer's, or Select by Name alone for an object row and the empty space (`None`). With several
/// layer rows selected and `row` among them, Delete Layer and Merge Layers act on all of them.
fn menu_entries(app: &DesignApp, model: &LayersModel, picked: &ListSelection<LayerId>, row: Option<LayerKey>) -> Vec<MenuEntry> {
    let tr = |text: &str| crate::i18n::tr(&app.ui.language, text).to_owned();
    let Some(layer) = row.and_then(LayerKey::layer).and_then(|id| model.doc.layer(id)) else {
        return vec![MenuEntry::SelectByName(tr(list_select::SELECT_BY_NAME))];
    };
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
        let into = if picked.contains(&model.active) { Some(model.active) } else { picked.first_picked().copied() };
        let ids: Vec<u64> = picked.keys().iter().map(|l| l.0).collect();
        entries.push(MenuEntry::Item(tr("Merge Layers"), ("layer.merge", json!({"ids": ids, "into": into.map(|l| l.0)}))));
    } else if model.active != layer.id {
        let merge = json!({"ids": [model.active.0, id], "into": model.active.0});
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

/// The footer bar: the page and layer count at its start, Delete Layer and Create New Layer at its end. Delete Layer
/// deletes the selected layer rows, else the active layer. Layer rows dropped on Create New Layer are duplicated.
fn footer(app: &DesignApp, model: &LayersModel, picked: &ListSelection<LayerId>, ui: &mut Ui) -> Vec<Command> {
    let tr = |text: &str| crate::i18n::tr(&app.ui.language, text).to_owned();
    let layers = crate::i18n::count_label(&app.ui.language, if model.doc.layers.len() == 1 { "layer" } else { "layers" }, model.doc.layers.len());
    let location = location(app, model);
    let status = if location.is_empty() { layers } else { format!("{}, {layers}", location) };
    let actions = [
        FooterAction::new(
            IconSpec::svg(crate::icons::id("trash")),
            if picked.len() > 1 { tr("Delete {n} Layers").replace("{n}", &picked.len().to_string()) } else { tr("Delete Layer") },
        ),
        FooterAction::new(IconSpec::svg(crate::icons::id("plus")), tr("Create New Layer"))
            .accepts_drops::<LayersDrag<LayerKey>>(|drag| drag.layers().iter().all(|row| row.is_layer())),
    ];
    let (bar, _) = FooterBar::actions(actions).id_salt("layers_footer").show_footer_leading(ui, |ui, _| {
        Text::new(status.clone()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
    });
    let mut commands = Vec::new();
    match bar.picked {
        Some(0) if picked.is_empty() => commands.push(("layer.delete", json!({"id": model.active.0}))),
        Some(0) => commands.push(("layer.delete", json!({"ids": picked.keys().iter().map(|l| l.0).collect::<Vec<_>>()}))),
        Some(1) => commands.push(("layer.new", json!({}))),
        _ => {}
    }
    if let Some(dropped) = &bar.dropped
        && dropped.index == 1
        && let Some(drag) = dropped.payload::<LayersDrag<LayerKey>>()
    {
        let ids: Vec<u64> = drag.layers().iter().filter_map(|row| row.layer()).map(|id| id.0).collect();
        commands.push(("layer.duplicate", json!({"ids": ids})));
    }
    commands
}

/// The page or parent in view, for the footer.
fn location(app: &DesignApp, model: &LayersModel) -> String {
    match model.spread {
        SpreadRef::Doc(spread) => {
            let page = crate::canvas::current_spread_page(app).map_or(0, |(_, page)| page);
            let page = app.session.page_label(model.doc.first_page_of_spread(spread) + page);
            format!("{}: {page}", crate::i18n::tr(&app.ui.language, "Page"))
        }
        spread => model.doc.spread(spread).and_then(|spread| spread.parent.as_ref()).map(|parent| parent.label()).unwrap_or_default(),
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
    fn open(app: DesignApp) -> Window {
        open_with(app, 600.0, show)
    }

    fn open_with(mut app: DesignApp, height: f32, contents: impl Fn(&mut DesignApp, &mut Ui) + 'static) -> Window {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(320.0, height)).with_step_dt(0.05).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                contents(app, ui);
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
            craft_ui_widgets::runtime::drag::active::<LayersDrag<LayerKey>>(&h.ctx).is_some(),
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
        click_holding(h, at, Modifiers::COMMAND);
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
    fn rows_that_do_not_print_say_so_with_everything_inside_them() {
        let mut app = app();
        let ids = ["A", "B", "C"].map(|label| {
            let id = frame(&mut app);
            name(&mut app, id, label);
            id
        });
        let layer = app.session.active().unwrap().doc.item(ids[0]).unwrap().layer;
        let group = ItemId(app.run("object.group", json!({"ids": [ids[0].0, ids[1].0]})).unwrap()["id"].as_u64().unwrap());
        name(&mut app, group, "Pair");
        app.run("layer.new", json!({"name": "Art"})).unwrap();
        app.run("selection.set", json!({"ids": [ids[2].0]})).unwrap();
        let mut h = open(app);
        let at = center(&h, "Expand Pair");
        click_at(&mut h, at);
        let marked = |h: &Window| -> Vec<&str> {
            let says_so =
                |label: &&str| h.query_all_by_label(label).any(|n| n.accesskit_node().description().is_some_and(|d| d.contains("Nonprinting")));
            ["Art", "Layer 1", "Pair", "A", "B", "C"].into_iter().filter(says_so).collect()
        };
        assert_eq!(marked(&h), Vec::<&str>::new());
        h.state_mut().run("object.attributes", json!({"ids": [group.0], "nonprinting": true})).unwrap();
        steps(&mut h, 3);
        assert_eq!(marked(&h), ["Pair", "A", "B"]);
        h.state_mut().run("layer.set", json!({"id": layer.0, "printable": false})).unwrap();
        steps(&mut h, 3);
        assert_eq!(marked(&h), ["Layer 1", "Pair", "A", "B", "C"]);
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

    fn stacking_key(h: &mut Window, key: Key, modifiers: Modifiers) {
        let key = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        h.input_mut().events.extend([Event::ModifiersChanged(modifiers), key(true)]);
        steps(h, 1);
        event(h, key(false));
        event(h, Event::ModifiersChanged(Modifiers::NONE));
        steps(h, 3);
    }

    fn send_row_to_back(h: &mut Window) {
        stacking_key(h, Key::OpenBracket, Modifiers::COMMAND | Modifiers::SHIFT);
    }

    /// As InDesign's Arrange commands, which work within a layer; a drag with Cmd held is the way onto such a layer.
    #[test]
    fn a_stacking_key_never_moves_the_focused_object_row_onto_a_locked_or_hidden_layer() {
        for flag in [json!({"locked": true}), json!({"visible": false})] {
            for (label, key) in [("X", Key::OpenBracket), ("A", Key::CloseBracket)] {
                for mods in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT] {
                    let (mut h, a, x, art, l1) = objects_on_two_layers();
                    let mut set = flag.clone();
                    set["id"] = json!(if label == "X" { l1.0 } else { art.0 });
                    h.state_mut().run("layer.set", set).unwrap();
                    steps(&mut h, 3);
                    let at = center(&h, label);
                    click_at(&mut h, at);
                    stacking_key(&mut h, key, mods);
                    assert_eq!((layer_of(&h, a), layer_of(&h, x)), (l1, art), "{label} with {key:?}, {mods:?} and {flag}");
                    assert_eq!(journal(&h, "object.reorder"), 0, "no undo step for {label} with {key:?}, {mods:?} and {flag}");
                }
            }
        }
    }

    #[test]
    fn a_stacking_key_restacks_an_object_inside_its_own_locked_layer() {
        let (mut h, _, _, art, _) = objects_on_two_layers();
        let y = frame(h.state_mut());
        name(h.state_mut(), y, "Y");
        h.state_mut().run("layer.set", json!({"id": art.0, "locked": true})).unwrap();
        steps(&mut h, 3);
        assert_eq!(stacks(&h)[0], ["Y", "X"]);
        let at = center(&h, "Y");
        click_at(&mut h, at);
        send_row_to_back(&mut h);
        assert_eq!(stacks(&h)[0], ["X", "Y"]);
    }

    /// The release of a drag delivers its drop one pass later, so a stacking key can arrive in the same pass.
    #[test]
    fn a_deferred_row_drop_and_stacking_key_keep_their_own_modifiers() {
        let drop_and_key = |h: &mut Window, from: egui::Pos2, to: egui::Pos2| {
            event(h, Event::PointerMoved(from));
            steps(h, 2);
            event(h, button(from, PointerButton::Primary, true, Modifiers::NONE));
            steps(h, 1);
            for k in 1..=8 {
                event(h, Event::PointerMoved(from.lerp(to, k as f32 / 8.0)));
            }
            steps(h, 2);
            let before = stacks(h);
            event(h, button(to, PointerButton::Primary, false, Modifiers::NONE));
            assert_eq!(stacks(h), before, "the release has not delivered the row drop yet");
            send_row_to_back(h);
        };
        let window = || {
            let (mut h, _, _, _, l1) = objects_on_two_layers();
            for label in ["Y", "Z"] {
                let id = frame(h.state_mut());
                name(h.state_mut(), id, label);
            }
            h.state_mut().run("layer.set", json!({"id": l1.0, "locked": true})).unwrap();
            steps(&mut h, 3);
            assert_eq!(stacks(&h), [&["Z", "Y", "X"][..], &["A"]]);
            h
        };

        // The drop puts Y above Z, then the key sends it to the back: two undo steps, in that order.
        let mut h = window();
        let at = center(&h, "Y");
        click_at(&mut h, at);
        let to = rect_of(&h, "Z").center_top() + egui::vec2(0.0, 1.0);
        drop_and_key(&mut h, at, to);
        assert_eq!(stacks(&h), [&["Z", "X", "Y"][..], &["A"]]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(stacks(&h), [&["Y", "Z", "X"][..], &["A"]], "the row drop landed before the key");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(stacks(&h), [&["Z", "Y", "X"][..], &["A"]]);

        // The key's Cmd doesn't force the drop onto the locked layer, and the refused drop doesn't stop the key.
        let mut h = window();
        let at = center(&h, "Y");
        click_at(&mut h, at);
        let to = center(&h, "Layer 1");
        drop_and_key(&mut h, at, to);
        assert_eq!(stacks(&h), [&["Z", "X", "Y"][..], &["A"]]);
        assert_eq!(journal(&h, "object.reorder"), 1);
    }

    /// A closed group or a multi-state object stands in the list for a selected object inside it, without being
    /// selected itself.
    #[test]
    fn a_row_that_stands_for_an_object_inside_it_moves_alone_and_not_with_others() {
        for make in ["object.group", "states.create"] {
            for (grabbed, order) in [("C", ["C", "D", "S"]), ("S", ["S", "D", "C"])] {
                for by_key in [false, true] {
                    let mut app = app();
                    let [d, a, b, c] = [(); 4].map(|()| frame(&mut app));
                    name(&mut app, d, "D");
                    name(&mut app, c, "C");
                    let stands = ItemId(app.run(make, json!({"ids": [a.0, b.0]})).unwrap()["id"].as_u64().unwrap());
                    name(&mut app, stands, "S");
                    let mut h = open(app);
                    // The click gives the row the key focus.
                    let at = center(&h, grabbed);
                    click_at(&mut h, at);
                    let ids = if grabbed == "C" { [a.0, c.0] } else { [c.0, a.0] };
                    h.state_mut().run("selection.set", json!({"ids": ids})).unwrap();
                    steps(&mut h, 3);
                    assert!(row_selected(&h, "S") && row_selected(&h, "C"));
                    assert_eq!(stacks(&h), [["C", "S", "D"]]);
                    if by_key {
                        send_row_to_back(&mut h);
                    } else {
                        let (at, last) = (center(&h, grabbed), rect_of(&h, "D"));
                        drag(&mut h, at, egui::pos2(last.center().x, last.bottom() - 1.0));
                    }
                    let back_to_front: Vec<String> = doc(&h).spreads[0].items.iter().map(|item| item.name.clone()).collect();
                    assert_eq!(back_to_front, order, "{grabbed} sent below D, {make}, by a key: {by_key}");
                }
            }
        }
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
    fn a_selected_object_row_takes_the_selected_objects_of_its_layer_along() {
        let (mut h, a, x, art, l1) = objects_on_two_layers();
        h.state_mut().run("layer.activate", json!({"id": l1.0})).unwrap();
        let b = frame(h.state_mut());
        name(h.state_mut(), b, "B");
        h.state_mut().run("selection.set", json!({"ids": [a.0, b.0, x.0]})).unwrap();
        steps(&mut h, 3);
        let x_row = rect_of(&h, "X");
        let at = center(&h, "A");
        drag(&mut h, at, egui::pos2(x_row.center().x, x_row.top() + 1.0));
        assert_eq!([layer_of(&h, a), layer_of(&h, b), layer_of(&h, x)], [art; 3]);
        let order: Vec<ItemId> = doc(&h).spreads[0].items.iter().map(|i| i.id).collect();
        assert_eq!(order, [x, a, b], "A and B keep their order, above X");
    }

    #[test]
    fn objects_stay_out_of_other_groups_and_inside_a_layer() {
        let mut app = app();
        let [m1, m2, a] = [(); 3].map(|()| frame(&mut app));
        for (id, label) in [(m1, "M1"), (m2, "M2"), (a, "A")] {
            name(&mut app, id, label);
        }
        let group = ItemId(app.run("object.group", json!({"ids": [m1.0, m2.0]})).unwrap()["id"].as_u64().unwrap());
        name(&mut app, group, "Pair");
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = open(app);
        let at = center(&h, "Expand Pair");
        click_at(&mut h, at);
        let before = doc(&h).clone();
        let row = rect_of(&h, "M1");
        let at = center(&h, "A");
        drag(&mut h, at, egui::pos2(row.center().x, row.top() + 1.0));
        assert_eq!(doc(&h), &before, "an outsider stays out of the group");
        let row = rect_of(&h, "M2");
        let at = center(&h, "M1");
        drag(&mut h, at, egui::pos2(row.center().x, row.top() + 1.0));
        let members: Vec<ItemId> = doc(&h).item(group).unwrap().children().iter().map(|i| i.id).collect();
        assert_eq!(members, [m2, m1], "a member moves within its group");
        let row = rect_of(&h, "Layer 1");
        let at = center(&h, "M1");
        drag(&mut h, at, egui::pos2(row.center().x, row.top() + 1.0));
        let order: Vec<ItemId> = doc(&h).spreads[0].items.iter().map(|i| i.id).collect();
        assert_eq!(order, [group, a, m1], "above the layer's row a member leaves the group for the top of that layer");
    }

    #[test]
    fn a_stacking_key_moves_the_rows_of_the_last_picked_rows_group_when_the_selection_spans_two() {
        for a_last in [true, false] {
            let mut app = app();
            let [m1, m2, a] = [(); 3].map(|()| frame(&mut app));
            for (id, label) in [(m1, "M1"), (m2, "M2"), (a, "A")] {
                name(&mut app, id, label);
            }
            let group = ItemId(app.run("object.group", json!({"ids": [m1.0, m2.0]})).unwrap()["id"].as_u64().unwrap());
            name(&mut app, group, "Pair");
            app.run("selection.set", json!({"ids": []})).unwrap();
            let mut h = open(app);
            let order = |h: &Window| doc(h).spreads[0].items.iter().map(|i| i.id).collect::<Vec<_>>();
            assert_eq!(order(&h), [group, a]);
            let (first, last) = if a_last { ("M2", "A") } else { ("A", "M2") };
            for label in ["Expand Pair", first] {
                let at = center(&h, label);
                click_at(&mut h, at);
            }
            let at = center(&h, last);
            cmd_click(&mut h, at);
            assert_eq!(h.state().session.active().unwrap().selection.items, if a_last { [m2, a] } else { [a, m2] });
            send_row_to_back(&mut h);
            let members: Vec<ItemId> = doc(&h).item(group).unwrap().children().iter().map(|i| i.id).collect();
            if a_last {
                assert_eq!(order(&h), [a, group], "A moves behind the group");
                assert_eq!(members, [m1, m2], "M2 stays where it is");
            } else {
                assert_eq!(order(&h), [group, a], "M2 stays in the group, and A where it is");
                assert_eq!(members, [m2, m1], "M2 moves behind M1");
            }
        }
    }

    #[test]
    fn a_layer_dropped_where_it_is_adds_no_undo_step() {
        let (app, _, _) = two_layers();
        let mut h = open(app);
        let row = rect_of(&h, "Layer 1");
        let at = center(&h, "Art");
        drag(&mut h, at, egui::pos2(row.center().x, row.top() + 1.0));
        assert_eq!(layer_names(&h), ["Art", "Layer 1"]);
        assert_eq!(journal(&h, "layer.move"), 0);
    }

    #[test]
    fn a_selection_square_dropped_on_an_object_row_moves_the_selection_to_that_rows_layer() {
        let (mut h, a, _, art, l1) = objects_on_two_layers();
        h.state_mut().run("selection.set", json!({"ids": [a.0]})).unwrap();
        for (locked, mods, landed) in [(true, Modifiers::NONE, l1), (true, Modifiers::COMMAND, art), (false, Modifiers::NONE, art)] {
            h.state_mut().run("object.setLayer", json!({"ids": [a.0], "layer": l1.0})).unwrap();
            h.state_mut().run("layer.set", json!({"id": art.0, "locked": locked})).unwrap();
            steps(&mut h, 3);
            let square = h.get_by_label("Select; drag to move the selection to another layer").rect().center();
            let at = center(&h, "X");
            drag_with(&mut h, square, at, mods);
            assert_eq!(layer_of(&h, a), landed, "locked: {locked}, {mods:?}");
        }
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
    fn a_cleared_name_field_of_an_unnamed_object_adds_no_undo_step() {
        let (mut h, id) = rename_target();
        let row = center(&h, "<rectangle>");
        start_rename(&mut h, row);
        let all = Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND };
        event(&mut h, all);
        press_key(&mut h, Key::Backspace);
        press_key(&mut h, Key::Enter);
        assert!(!renaming(&h) && doc(&h).item(id).unwrap().name.is_empty());
        assert_eq!(journal(&h, "object.rename"), 0);
    }

    #[test]
    fn a_typed_name_loses_its_outer_spaces_and_one_that_then_changes_nothing_adds_no_undo_step() {
        let (mut h, id) = rename_target();
        for (typed, name, steps_added) in
            [("   ", "", 0), (" rectangle ", "", 0), ("  Hero  bottle ", "Hero  bottle", 1), ("Hero  bottle  ", "Hero  bottle", 0), ("   ", "", 1)]
        {
            let before = journal(&h, "object.rename");
            let old = doc(&h).item(id).unwrap().name.clone();
            let row = center(&h, if old.is_empty() { "<rectangle>" } else { &old });
            start_rename(&mut h, row);
            // The field opens with its text selected, so typing replaces it.
            editor_field(&h).expect("the name field is open").type_text(typed);
            steps(&mut h, 2);
            press_key(&mut h, Key::Enter);
            assert!(!renaming(&h), "{typed:?}");
            assert_eq!(doc(&h).item(id).unwrap().name, name, "{typed:?} over {old:?}");
            assert_eq!(journal(&h, "object.rename") - before, steps_added, "{typed:?} over {old:?}");
        }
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
    fn enter_in_the_pass_of_a_click_opens_the_layer_the_click_picks_out_of_several() {
        let (app, art, _) = two_layers();
        let mut h = open(app);
        let (upper, lower) = (center(&h, "Art"), center(&h, "Layer 1"));
        click_at(&mut h, upper);
        click_holding(&mut h, lower, Modifiers::SHIFT);
        assert_eq!(picked_layers(&h).len(), 2);
        steps(&mut h, 12);
        event(&mut h, Event::PointerMoved(upper));
        for pressed in [true, false] {
            h.input_mut().events.push(button(upper, PointerButton::Primary, pressed, Modifiers::NONE));
        }
        event(&mut h, Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
        steps(&mut h, 3);
        assert_eq!(picked_layers(&h), [art]);
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("layerSettings"));
    }

    #[test]
    fn the_eye_and_lock_tooltips_name_the_action_in_the_apps_language() {
        let (mut app, art, _) = two_layers();
        app.ui.language = "fr".into();
        app.run("layer.set", json!({"id": art.0, "locked": true})).unwrap();
        let mut h = open(app);
        for (cell, action) in [("Visibility Art", "Hide"), ("Lock Art", "Unlock")] {
            let tip = crate::i18n::tr("fr", action);
            assert_ne!(tip, action);
            assert!(!shows(&h, tip));
            let at = center(&h, cell);
            event(&mut h, Event::PointerMoved(at));
            steps(&mut h, 40);
            assert!(shows(&h, tip), "{cell}");
        }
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

    /// The labels of the open menu's rows, from the top.
    fn menu_labels(h: &Window) -> Vec<String> {
        let mut rows: Vec<_> = h
            .query_all_by_role(egui::accesskit::Role::MenuItem)
            .map(|node| (node.rect().min.y, node.accesskit_node().label().unwrap_or_default()))
            .collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        rows.into_iter().map(|(_, label)| label).collect()
    }

    #[test]
    fn a_rows_menu_has_the_panels_rows_and_no_others() {
        let (app, _, _) = two_layers();
        let mut h = open(app);
        let common = ["Hide Others", "Lock Others", "Show All Layers", "Unlock All Layers", "Delete Unused Layers", list_select::SELECT_BY_NAME];
        for (layer, merge) in [("Art", None), ("Layer 1", Some("Merge into Active Layer"))] {
            let at = center(&h, layer);
            click_with(&mut h, at, PointerButton::Secondary);
            let own = [format!("Layer Options for \"{layer}\"…"), format!("Duplicate Layer \"{layer}\"")];
            let rest = ["Delete Layer", "Move Selection Here"].into_iter().chain(merge).chain(common).map(str::to_owned);
            assert_eq!(menu_labels(&h), own.into_iter().chain(rest).collect::<Vec<_>>(), "{layer}");
            press_key(&mut h, Key::Escape);
        }
        let at = center(&h, "Expand Layer 1");
        click_at(&mut h, at);
        let at = center(&h, "A");
        click_with(&mut h, at, PointerButton::Secondary);
        assert_eq!(menu_labels(&h), [list_select::SELECT_BY_NAME], "an object row");
    }

    #[test]
    fn a_right_click_opens_no_menu_of_the_pages_panel_docked_above() {
        let (app, _, _) = two_layers();
        let pages = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 400.0));
        let mut h = open_with(app, 800.0, move |app, ui| {
            for (rect, layers) in [(pages, false), (pages.translate(egui::vec2(0.0, 400.0)), true)] {
                ui.scope_builder(egui::UiBuilder::new().id_salt(layers).max_rect(rect), |ui| {
                    ui.set_clip_rect(rect);
                    if layers { show(app, ui) } else { crate::panels::pages::show(app, ui) }
                });
            }
        });
        let at = center(&h, "Art");
        assert!(at.y > pages.max.y, "the layer's row lies under the Pages panel");
        click_with(&mut h, at, PointerButton::Secondary);
        assert!(shows(&h, "Delete Unused Layers"), "the layer's menu opens");
        assert!(!shows(&h, "Insert Pages…"), "the Pages menu stays closed");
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

    fn picked_names(h: &Window) -> Vec<String> {
        picked_layers(h).iter().map(|id| doc(h).layer(*id).unwrap().name.clone()).collect()
    }

    fn click_holding(h: &mut Window, at: egui::Pos2, mods: Modifiers) {
        event(h, Event::ModifiersChanged(mods));
        event(h, Event::PointerMoved(at));
        event(h, button(at, PointerButton::Primary, true, mods));
        event(h, button(at, PointerButton::Primary, false, mods));
        event(h, Event::ModifiersChanged(Modifiers::NONE));
        steps(h, 3);
    }

    fn visible(h: &Window) -> Vec<bool> {
        doc(h).layers.iter().map(|layer| layer.visible).collect()
    }

    #[test]
    fn escape_during_an_eye_sweep_restores_every_row() {
        let (app, _, _) = two_layers();
        let mut h = open(app);
        let (from, to) = (center(&h, "Visibility Art"), center(&h, "Visibility Layer 1"));
        event(&mut h, Event::PointerMoved(from));
        event(&mut h, button(from, PointerButton::Primary, true, Modifiers::NONE));
        event(&mut h, Event::PointerMoved(to));
        steps(&mut h, 2);
        assert_eq!(visible(&h), [false, false], "the sweep hides the rows it crosses");
        press_key(&mut h, Key::Escape);
        event(&mut h, button(to, PointerButton::Primary, false, Modifiers::NONE));
        steps(&mut h, 3);
        assert_eq!(visible(&h), [true, true]);
    }

    #[test]
    fn a_sweep_released_in_the_pass_it_crosses_a_row_runs_one_command_per_row() {
        for passes in [&[2, 1][..], &[1, 2], &[3]] {
            let (app, _, _) = two_layers();
            let mut h = open(app);
            let before = journal(&h, "layer.set");
            let (from, to) = (center(&h, "Visibility Art"), center(&h, "Visibility Layer 1"));
            event(&mut h, Event::PointerMoved(from));
            steps(&mut h, 2);
            let mut events = [
                button(from, PointerButton::Primary, true, Modifiers::NONE),
                Event::PointerMoved(to),
                button(to, PointerButton::Primary, false, Modifiers::NONE),
            ]
            .into_iter();
            for count in passes {
                h.input_mut().events.extend(events.by_ref().take(*count));
                steps(&mut h, 1);
            }
            steps(&mut h, 3);
            assert_eq!(visible(&h), [false, false], "events per pass: {passes:?}");
            assert_eq!(journal(&h, "layer.set") - before, 2, "events per pass: {passes:?}");
        }
    }

    #[test]
    fn a_right_click_on_an_eye_or_lock_cell_opens_the_rows_menu() {
        for column in ["Visibility", "Lock"] {
            let (mut h, _, _, _, _) = objects_on_two_layers();
            let at = center(&h, &format!("{column} Art"));
            click_with(&mut h, at, PointerButton::Secondary);
            assert!(shows(&h, "Duplicate Layer \"Art\"") && !shows(&h, "No Color"), "{column} of a layer");
            press_key(&mut h, Key::Escape);
            let at = center(&h, &format!("{column} X"));
            click_with(&mut h, at, PointerButton::Secondary);
            assert!(shows(&h, list_select::SELECT_BY_NAME) && !shows(&h, "Delete Unused Layers"), "{column} of an object");
        }
    }

    #[test]
    fn a_hidden_rows_eye_cell_is_empty_and_a_click_on_it_shows_the_row() {
        /// The shapes drawn inside the cell, which leaves out the row's own fills.
        fn drawn(h: &Window, cell: egui::Rect) -> usize {
            let inside = |shape: &egui::Shape| {
                let at = shape.visual_bounding_rect();
                at.is_positive() && cell.contains_rect(at)
            };
            fn count(shape: &egui::Shape, inside: &dyn Fn(&egui::Shape) -> bool) -> usize {
                match shape {
                    egui::Shape::Vec(shapes) => shapes.iter().map(|shape| count(shape, inside)).sum(),
                    shape => usize::from(inside(shape)),
                }
            }
            h.output().shapes.iter().map(|shape| count(&shape.shape, &inside)).sum()
        }
        let (mut h, _, x, art, _) = objects_on_two_layers();
        for (label, is_layer) in [("Visibility Art", true), ("Visibility X", false)] {
            for shown in [false, true] {
                let cell = rect_of(&h, label);
                click_at(&mut h, cell.center());
                event(&mut h, Event::PointerMoved(egui::pos2(160.0, 500.0)));
                steps(&mut h, 3);
                let visible = if is_layer { doc(&h).layer(art).unwrap().visible } else { !doc(&h).item(x).unwrap().hidden };
                assert_eq!(visible, shown, "{label}");
                assert_eq!(drawn(&h, cell) > 0, shown, "{label}: the eye is drawn only while the row shows");
            }
        }
    }

    #[test]
    fn alt_on_an_eye_flips_that_row_alone() {
        let (mut h, _, x, art, _) = objects_on_two_layers();
        for (label, is_layer) in [("Visibility Art", true), ("Visibility X", false)] {
            for on in [false, true] {
                let at = center(&h, label);
                click_holding(&mut h, at, Modifiers::ALT);
                let shown = if is_layer { doc(&h).layer(art).unwrap().visible } else { !doc(&h).item(x).unwrap().hidden };
                assert_eq!(shown, on, "{label}");
                assert!(doc(&h).layers[1].visible, "the other layer stays as it was");
            }
        }
    }

    #[test]
    fn a_dragged_layer_lands_between_layers_wherever_it_is_dropped_on_one() {
        // The lower half of a closed layer, and of the last object of an open one.
        for (open_it, label) in [(false, "Layer 1"), (true, "A")] {
            let (app, _, _) = two_layers();
            let mut h = open(app);
            if open_it {
                let at = center(&h, "Expand Layer 1");
                click_at(&mut h, at);
            }
            let from = center(&h, "Art");
            let row = rect_of(&h, label);
            drag(&mut h, from, row.center() + egui::vec2(0.0, 2.0));
            assert_eq!(layer_names(&h), ["Layer 1", "Art"], "dropped on {label}");
            assert_eq!(journal(&h, "layer.move"), 1);
        }
    }

    #[test]
    fn a_second_shift_click_extends_from_the_first_layer() {
        let mut app = app();
        for name in ["Three", "Two", "One"] {
            app.run("layer.new", json!({"name": name})).unwrap();
        }
        let a = frame(&mut app);
        name(&mut app, a, "A");
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = open(app);
        // The active layer is open: a range over its object leaves the object out.
        assert!(shows(&h, "A"));
        let at = center(&h, "One");
        click_at(&mut h, at);
        for (label, expected) in [("Two", &["One", "Two"][..]), ("Three", &["One", "Two", "Three"]), ("Two", &["One", "Two"])] {
            let at = center(&h, label);
            click_holding(&mut h, at, Modifiers::SHIFT);
            assert_eq!(picked_names(&h), expected, "Shift+click on {label}");
        }
        let active = h.state().session.active().unwrap().active_layer;
        assert_eq!(doc(&h).layer(active).unwrap().name, "Two", "the row clicked last is the active layer");
    }

    /// Two spreads with the first in view.
    fn two_spreads() -> DesignApp {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.run("file.new", json!({"pages": 2, "facingPages": false})).unwrap();
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));
        app
    }

    #[test]
    fn a_layers_square_stays_filled_for_a_selection_on_another_spread() {
        let mut app = two_spreads();
        let id = app.run("frame.create", json!({"spread": SpreadRef::Doc(1), "rect": [36, 36, 100, 100]})).unwrap()["id"].as_u64().unwrap();
        let art = LayerId(app.run("layer.new", json!({"name": "Art"})).unwrap()["id"].as_u64().unwrap());
        app.run("selection.set", json!({"ids": [id]})).unwrap();
        crate::canvas::show_spread(&mut app, SpreadRef::Doc(0));
        let mut h = open(app);
        assert!(shows(&h, "Page: 1, 2 layers"));
        let square = h.get_by_label("Select; drag to move the selection to another layer").rect().center();
        let to = center(&h, "Art");
        drag(&mut h, square, to);
        assert_eq!(layer_of(&h, ItemId(id)), art);
    }

    #[test]
    fn a_new_selection_scrolls_to_the_object_selected_last_on_the_spread_in_view() {
        let mut app = two_spreads();
        let ids: Vec<ItemId> = (0..60).map(|_| frame(&mut app)).collect();
        for (at, id) in ids.iter().enumerate() {
            name(&mut app, *id, &format!("Object {at}"));
        }
        let far = app.run("frame.create", json!({"spread": SpreadRef::Doc(1), "rect": [36, 36, 100, 100]})).unwrap()["id"].as_u64().unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        crate::canvas::show_spread(&mut app, SpreadRef::Doc(0));
        let mut h = open(app);
        assert!(!shows(&h, "Object 30") && !shows(&h, "Object 0"), "the list is longer than the panel");
        h.state_mut().run("selection.set", json!({"ids": [ids[59].0, ids[30].0, far]})).unwrap();
        crate::canvas::show_spread(h.state_mut(), SpreadRef::Doc(0));
        steps(&mut h, 6);
        assert!(shows(&h, "Object 30"));
    }

    /// The rows of an open layer lie between it and the next layer, so its own place is two gaps.
    #[test]
    fn an_open_layer_dropped_where_it_is_runs_nothing() {
        let (mut app, _, _) = two_layers();
        let x = frame(&mut app);
        name(&mut app, x, "X");
        let mut h = open(app);
        assert!(shows(&h, "X"));
        let row = rect_of(&h, "Layer 1");
        let at = center(&h, "Art");
        drag(&mut h, at, egui::pos2(row.center().x, row.top() + 1.0));
        assert_eq!(layer_names(&h), ["Art", "Layer 1"]);
        assert_eq!(journal(&h, "layer.move"), 0);
    }

    #[test]
    fn an_object_inside_a_multi_state_object_shows_as_that_object() {
        let mut app = app();
        let [a, b, c] = [(); 3].map(|()| frame(&mut app));
        name(&mut app, c, "C");
        let states = ItemId(app.run("states.create", json!({"ids": [a.0, b.0]})).unwrap()["id"].as_u64().unwrap());
        name(&mut app, states, "MS");
        app.run("selection.set", json!({"ids": [states.0]})).unwrap();
        app.run("select.content", json!({})).unwrap();
        let inside = app.session.active().unwrap().selection.items.clone();
        assert_ne!(inside, [states]);
        let mut h = open(app);
        assert!(row_selected(&h, "MS"));
        assert!(!row_selected(&h, "Layer 1"));
        let at = center(&h, "C");
        cmd_click(&mut h, at);
        let now = &h.state().session.active().unwrap().selection.items;
        assert!(now.contains(&inside[0]) && now.contains(&c), "{now:?}");
    }

    #[test]
    fn several_layer_rows_drag_together_in_one_undo_step() {
        let mut app = app();
        for name in ["Three", "Two", "One"] {
            app.run("layer.new", json!({"name": name})).unwrap();
        }
        let start = ["One", "Two", "Three", "Layer 1"];
        let mut h = open(app);
        let pick_two = |h: &mut Window| {
            let at = center(h, "Two");
            click_at(h, at);
            let at = center(h, "One");
            click_holding(h, at, Modifiers::SHIFT);
        };
        pick_two(&mut h);
        let (from, last) = (center(&h, "Two"), rect_of(&h, "Layer 1"));
        drag(&mut h, from, egui::pos2(last.center().x, last.bottom() - 1.0));
        assert_eq!(layer_names(&h), ["Three", "Layer 1", "One", "Two"]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(layer_names(&h), start);

        steps(&mut h, 3);
        pick_two(&mut h);
        let (from, to) = (center(&h, "Two"), center(&h, "Create New Layer"));
        drag(&mut h, from, to);
        assert_eq!(layer_names(&h), ["One copy", "One", "Two copy", "Two", "Three", "Layer 1"]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(layer_names(&h), start, "one undo step");
    }

    /// Each layer's objects topmost first, by name.
    fn stacks(h: &Window) -> Vec<Vec<String>> {
        let on = |layer: LayerId| doc(h).spreads[0].items.iter().rev().filter(move |item| item.layer == layer).map(|item| item.name.clone());
        doc(h).layers.iter().map(|layer| on(layer.id).collect()).collect()
    }

    /// Cmd+[ and Cmd+], with or without Shift, stop at the edge of the object's own layer or group.
    #[test]
    fn stacking_keys_at_a_layers_edge() {
        let far = Modifiers::COMMAND | Modifiers::SHIFT;
        for (row, key, mods, upper, lower) in [
            ("X", Key::OpenBracket, Modifiers::COMMAND, &["Y", "X"][..], &["B", "A"][..]),
            ("Y", Key::OpenBracket, Modifiers::COMMAND, &["X", "Y"], &["B", "A"]),
            ("X", Key::OpenBracket, far, &["Y", "X"], &["B", "A"]),
            ("Y", Key::OpenBracket, far, &["X", "Y"], &["B", "A"]),
            ("B", Key::CloseBracket, Modifiers::COMMAND, &["Y", "X"], &["B", "A"]),
            ("A", Key::CloseBracket, Modifiers::COMMAND, &["Y", "X"], &["A", "B"]),
            ("B", Key::CloseBracket, far, &["Y", "X"], &["B", "A"]),
            ("A", Key::CloseBracket, far, &["Y", "X"], &["A", "B"]),
        ] {
            let mut app = app();
            for label in ["A", "B"] {
                let id = frame(&mut app);
                name(&mut app, id, label);
            }
            app.run("layer.new", json!({"name": "Art"})).unwrap();
            for label in ["X", "Y"] {
                let id = frame(&mut app);
                name(&mut app, id, label);
            }
            app.run("selection.set", json!({"ids": []})).unwrap();
            let mut h = open(app);
            let at = center(&h, "Expand Layer 1");
            click_at(&mut h, at);
            let start = stacks(&h);
            assert_eq!(start, [["Y", "X"], ["B", "A"]]);
            let at = center(&h, row);
            click_at(&mut h, at);
            stacking_key(&mut h, key, mods);
            assert_eq!(stacks(&h), [upper, lower], "{row} with {key:?} and {mods:?}");
            assert_eq!(journal(&h, "object.reorder"), usize::from(stacks(&h) != start), "{row} with {key:?} and {mods:?}");
        }
    }

    #[test]
    fn stacking_keys_keep_a_group_member_in_its_group() {
        let far = Modifiers::COMMAND | Modifiers::SHIFT;
        for (row, key, mods, order) in [
            ("P", Key::OpenBracket, Modifiers::COMMAND, ["P", "Q"]),
            ("Q", Key::CloseBracket, Modifiers::COMMAND, ["P", "Q"]),
            ("P", Key::OpenBracket, far, ["P", "Q"]),
            ("Q", Key::CloseBracket, far, ["P", "Q"]),
            ("P", Key::CloseBracket, far, ["Q", "P"]),
        ] {
            let mut app = app();
            let below = frame(&mut app);
            let members = ["P", "Q"].map(|label| {
                let id = frame(&mut app);
                name(&mut app, id, label);
                id.0
            });
            app.run("selection.set", json!({"ids": members})).unwrap();
            app.run("object.group", json!({})).unwrap();
            let group = app.session.active().unwrap().selection.items[0];
            name(&mut app, group, "G");
            let above = frame(&mut app);
            app.run("selection.set", json!({"ids": []})).unwrap();
            let mut h = open(app);
            let at = center(&h, "Expand G");
            click_at(&mut h, at);
            let at = center(&h, row);
            click_at(&mut h, at);
            stacking_key(&mut h, key, mods);
            let top: Vec<ItemId> = doc(&h).spreads[0].items.iter().map(|item| item.id).collect();
            assert_eq!(top, [below, group, above], "{row} with {key:?} and {mods:?}");
            let inside: Vec<String> = doc(&h).item(group).unwrap().children().iter().map(|item| item.name.clone()).collect();
            assert_eq!(inside, order, "{row} with {key:?} and {mods:?}");
        }
    }
}
