//! The entries of the Pages panel's menus and what each one does.

use designcraft_doc::SpreadId;
use serde_json::json;

use super::names::NamedList;
use super::selection::{select_parent, selected_parent, target_parent};
use super::spread_rows::{SpreadAct, spread_rows};
use super::{layout_index, open_create_alternate, open_layout_options, open_panel_options, open_parent_options};
use crate::DesignApp;

/// One parent command: Duplicate Parent Spread, Parent Options… or Delete Parent.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum ParentAction {
    Duplicate,
    Options,
    Delete,
}

impl ParentAction {
    const ALL: [ParentAction; 3] = [ParentAction::Duplicate, ParentAction::Options, ParentAction::Delete];

    fn label(self) -> &'static str {
        match self {
            ParentAction::Duplicate => "Duplicate Parent Spread",
            ParentAction::Options => "Parent Options…",
            ParentAction::Delete => "Delete Parent",
        }
    }

    fn run(self, app: &mut DesignApp, doc: &designcraft_doc::Document, id: SpreadId) {
        match self {
            ParentAction::Duplicate => {
                if let Ok(r) = app.run("layout.parents.duplicate", json!({"parent": id.0})) {
                    select_parent(app, r.get("id").and_then(serde_json::Value::as_u64).map(SpreadId));
                }
            }
            ParentAction::Options => open_parent_options(app, doc, id),
            ParentAction::Delete => {
                if app.run("layout.parents.delete", json!({"id": id.0})).is_ok() {
                    app.views.clear();
                    if selected_parent(app) == Some(id) {
                        select_parent(app, None);
                    }
                }
            }
        }
    }
}

/// What Color Label acts on.
#[derive(Clone)]
pub(super) enum LabelTarget {
    /// 0-based pages.
    Pages(Vec<usize>),
    Parent(SpreadId),
}

/// What an entry of a Pages panel menu does.
#[derive(Clone)]
pub(super) enum Act {
    InsertPages(usize),
    MovePages(Vec<usize>),
    MovePagesToDocument(Vec<usize>),
    DuplicateSpread {
        spreads: Vec<usize>,
        at_end: bool,
    },
    DeletePages(Vec<usize>),
    NewParent,
    Parent(ParentAction, SpreadId),
    ApplyParent(Vec<usize>),
    /// Override All Parent Page Items on these pages; `None`: on those its shortcut takes.
    OverrideParentItems(Option<Vec<usize>>),
    /// A command on a page's parent items: Remove All Local Overrides, Detach All.
    PageCommand {
        id: &'static str,
        page: usize,
    },
    CreateAlternate(usize),
    DuplicateAlternate(usize),
    AlternateOptions(usize),
    ExportLayout(usize),
    DeleteAlternate(usize),
    /// Numbering & Section Options… for the page named: the page the menu was opened on.
    Section(usize),
    /// Shuffling, joining, splitting and hiding spreads.
    Spread(SpreadAct),
    /// Page Attributes › Color Label: `color` as `layout.pages.colorLabel` takes it.
    ColorLabel {
        target: LabelTarget,
        color: &'static str,
    },
    PanelOptions,
    SelectByName(NamedList),
}

impl Act {
    /// Whether it acts on a page, a spread or its layout, and no dialog asks which.
    fn needs_page(&self) -> bool {
        match self {
            Act::DuplicateSpread { .. }
            | Act::DeletePages(_)
            | Act::OverrideParentItems(_)
            | Act::PageCommand { .. }
            | Act::DuplicateAlternate(_)
            | Act::AlternateOptions(_)
            | Act::DeleteAlternate(_)
            | Act::Section(_)
            | Act::ColorLabel { target: LabelTarget::Pages(_), .. } => true,
            Act::Spread(act) => !matches!(act, SpreadAct::DocumentShuffle(_) | SpreadAct::ShowHidden),
            Act::InsertPages(_)
            | Act::MovePages(_)
            | Act::MovePagesToDocument(_)
            | Act::NewParent
            | Act::Parent(..)
            | Act::ApplyParent(_)
            | Act::CreateAlternate(_)
            | Act::ExportLayout(_)
            | Act::ColorLabel { target: LabelTarget::Parent(_), .. }
            | Act::PanelOptions
            | Act::SelectByName(_) => false,
        }
    }

    /// Does it. `layouts` are the document's layouts, for the layout commands.
    pub(super) fn run(self, app: &mut DesignApp, doc: &designcraft_doc::Document, layouts: &[designcraft_doc::LayoutRange]) {
        match self {
            Act::InsertPages(page) => {
                crate::dialogs::open_insert_pages(app, page);
            }
            Act::MovePages(pages) => {
                crate::dialogs::open_move_pages(app, pages);
            }
            Act::MovePagesToDocument(pages) => {
                crate::dialogs::open_move_pages_to_document(app, pages);
            }
            Act::DuplicateSpread { spreads, at_end } => {
                let params = match spreads.as_slice() {
                    [si] if at_end => json!({"spread": si, "atEnd": true}),
                    [si] => json!({"spread": si}),
                    [] => return,
                    _ if at_end => json!({"spreads": spreads, "atEnd": true}),
                    _ => json!({"spreads": spreads}),
                };
                let _ = app.run("layout.pages.duplicateSpread", params);
            }
            Act::DeletePages(pages) => {
                if !pages.is_empty() {
                    let _ = crate::dialogs::delete_pages(app, pages);
                }
            }
            Act::NewParent => {
                crate::menus::activate(app, "layout.parents.new", &serde_json::Value::Null);
            }
            Act::Parent(action, id) => action.run(app, doc, id),
            Act::ApplyParent(pages) => {
                crate::dialogs::open_apply_parent(app, &pages);
            }
            Act::OverrideParentItems(pages) => {
                let params = pages.map_or(serde_json::Value::Null, |pages| json!({"pages": pages}));
                crate::menus::activate(app, "layout.overrideParentItems", &params);
            }
            Act::PageCommand { id, page } => {
                let _ = app.run(id, json!({"page": page}));
            }
            Act::CreateAlternate(k) => open_create_alternate(app, doc, layouts, k),
            Act::DuplicateAlternate(k) => {
                let _ = app.run("layout.alternate.duplicate", json!({"layout": k}));
            }
            Act::AlternateOptions(k) => open_layout_options(app, doc, layouts, k),
            Act::ExportLayout(k) => {
                let name = layouts.get(k).map(|l| l.name.clone());
                crate::export_batch_dialog::open(app, name.map(|n| vec![n]), None);
            }
            Act::DeleteAlternate(k) => {
                if app.run("layout.alternate.delete", json!({"layout": k})).is_ok() {
                    app.views.clear();
                }
            }
            Act::Section(page) => {
                section_options(app, page);
            }
            Act::Spread(act) => act.run(app, doc),
            Act::ColorLabel { target, color } => {
                let params = match target {
                    LabelTarget::Pages(pages) => json!({"pages": pages, "color": color}),
                    LabelTarget::Parent(id) => json!({"parent": id.0, "color": color}),
                };
                let _ = app.run("layout.pages.colorLabel", params);
            }
            Act::PanelOptions => open_panel_options(app),
            Act::SelectByName(part) => app.ui.pages_select_by_name = Some(part),
        }
    }
}

/// The check mark of a menu row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Checked {
    Off,
    On,
    /// On for some of what the row acts on, off for the rest.
    Mixed,
}

impl From<bool> for Checked {
    fn from(on: bool) -> Checked {
        if on { Checked::On } else { Checked::Off }
    }
}

/// Goes to a page picked in the panel, leaving Edit Parents, so that the canvas moves on document pages again and fits
/// the page's spread. Whether the page is in view: one on a hidden spread raises the alert instead, and leaves the
/// parents as they are.
pub(super) fn go_to_page_clicked(app: &mut DesignApp, page: usize) -> bool {
    let asks = crate::canvas::out_of_sight(app, page);
    if !asks && app.session.active().is_some_and(|st| st.editing_parents) {
        let _ = app.run("layout.parents.edit", json!({"on": false}));
        if let Some(view) = app.view_mut() {
            view.fitted = false;
        }
    }
    crate::canvas::go_to_page(app, page);
    !asks
}

/// Opens Numbering & Section Options for `page`, which it goes to first: the dialog is about the page in view.
pub(super) fn section_options(app: &mut DesignApp, page: usize) {
    let open = |app: &mut DesignApp| crate::menus::activate(app, "layout.section", &serde_json::Value::Null);
    if go_to_page_clicked(app, page) {
        open(app);
    } else {
        crate::canvas::hidden::after_answer(app, open);
    }
}

/// An entry of a Pages panel menu.
pub(super) enum MenuEntry {
    Item {
        label: String,
        enabled: bool,
        check: Option<Checked>,
        /// What it does, or, while it is disabled, why it can't run.
        hint: Option<String>,
        act: Act,
    },
    /// One of a submenu's exclusive choices, with the colour it stands for, if any.
    Choice {
        label: String,
        enabled: bool,
        chosen: bool,
        rgb: Option<[u8; 3]>,
        act: Act,
    },
    Sep,
    /// A submenu, which is a row that opens `items`.
    Sub {
        label: String,
        enabled: bool,
        items: Vec<MenuEntry>,
    },
}

impl MenuEntry {
    fn item(label: impl Into<String>, act: Act) -> MenuEntry {
        MenuEntry::Item { label: label.into(), enabled: true, check: None, hint: None, act }
    }

    fn enabled(mut self, on: bool) -> MenuEntry {
        if let MenuEntry::Item { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }
}

/// The entries of the menu on the panel's empty part, as InDesign's: the commands that need no page.
pub(super) fn empty_entries(lang: &str, selected: &[usize], cur: usize) -> Vec<MenuEntry> {
    let tr = |label: &str| crate::i18n::tr(lang, label).to_owned();
    let move_pages = if selected.is_empty() { vec![cur] } else { selected.to_vec() };
    vec![
        MenuEntry::item(tr("Insert Pages…"), Act::InsertPages(cur)),
        MenuEntry::item(tr("Move Pages…"), Act::MovePages(move_pages)),
        MenuEntry::Sep,
        MenuEntry::item(tr("Panel Options…"), Act::PanelOptions),
    ]
}

/// The entries of the commands on layout `k` of `count`: in its column header's menu and in the panel menu.
pub(super) fn layout_entries(lang: &str, count: usize, k: usize) -> Vec<MenuEntry> {
    let tr = |label: &str| crate::i18n::tr(lang, label).to_owned();
    vec![
        MenuEntry::item(tr("Create Alternate Layout…"), Act::CreateAlternate(k)),
        MenuEntry::item(tr("Duplicate Alternate Layout"), Act::DuplicateAlternate(k)),
        MenuEntry::item(tr("Alternate Layout Options…"), Act::AlternateOptions(k)),
        MenuEntry::item(tr("Export Layout…"), Act::ExportLayout(k)),
        MenuEntry::item(tr("Delete Alternate Layout"), Act::DeleteAlternate(k)).enabled(count > 1),
    ]
}

/// The parent commands. `target` set: each acts on that parent (named in the entry when `named`); unset: each is a
/// submenu of the parents.
pub(super) fn parent_entries(lang: &str, doc: &designcraft_doc::Document, target: Option<SpreadId>, named: bool) -> Vec<MenuEntry> {
    let tr = |label: &str| crate::i18n::tr(lang, label).to_owned();
    let label_of = |id: SpreadId| doc.parent_index(id).and_then(|i| doc.parents.get(i)).and_then(|p| p.parent.as_ref()).map(|i| i.label());
    let mut entries = vec![MenuEntry::item(tr("New Parent…"), Act::NewParent)];
    for action in ParentAction::ALL {
        let label = tr(action.label());
        entries.push(match target {
            Some(id) => {
                let shown = match label_of(id) {
                    Some(name) if named => format!("{} “{name}”", label.trim_end_matches('…')) + if label.ends_with('…') { "…" } else { "" },
                    _ => label,
                };
                MenuEntry::item(shown, Act::Parent(action, id))
            }
            None => MenuEntry::Sub {
                label: label.trim_end_matches('…').to_owned(),
                enabled: !doc.parents.is_empty(),
                items: doc
                    .parents
                    .iter()
                    .filter_map(|p| p.parent.as_ref().map(|info| MenuEntry::item(info.label(), Act::Parent(action, p.id))))
                    .collect(),
            },
        });
    }
    entries
}

/// The entries of parent `id`'s menu in the parents list.
pub(super) fn parent_menu_entries(lang: &str, doc: &designcraft_doc::Document, id: SpreadId) -> Vec<MenuEntry> {
    let mut entries = parent_entries(lang, doc, Some(id), false);
    entries.push(MenuEntry::Sep);
    entries.push(page_attributes(lang, doc, LabelTarget::Parent(id)));
    entries.extend(select_by_name_entries(lang, NamedList::Parents));
    entries
}

/// The end of the menu of a page's thumbnail or of a parent: the row that arms select-by-name in `part`.
pub(super) fn select_by_name_entries(lang: &str, part: NamedList) -> [MenuEntry; 2] {
    let label = crate::i18n::tr(lang, crate::list_select::SELECT_BY_NAME).to_owned();
    [MenuEntry::Sep, MenuEntry::item(label, Act::SelectByName(part))]
}

/// Page Attributes › Color Label for `target`. The label every target has of its own is the chosen one.
fn page_attributes(lang: &str, doc: &designcraft_doc::Document, target: LabelTarget) -> MenuEntry {
    let tr = |label: &str| crate::i18n::tr(lang, label).to_owned();
    // Each target's own label by the name the command takes: `parent` for a page without one.
    let (own, has_parent): (Vec<&str>, bool) = match &target {
        LabelTarget::Pages(pages) => {
            let pages: Vec<&designcraft_doc::Page> = pages.iter().filter_map(|abs| doc.page(*abs)).collect();
            (pages.iter().map(|p| p.color_label.as_ref().map_or("parent", |l| l.name())).collect(), pages.iter().any(|p| p.parent.is_some()))
        }
        LabelTarget::Parent(id) => {
            let info = doc.parent_index(*id).and_then(|i| doc.parents.get(i)).and_then(|p| p.parent.as_ref());
            (vec![info.and_then(|i| i.color_label.as_ref()).map_or("none", |l| l.name())], false)
        }
    };
    let shared = own.first().filter(|first| own.iter().all(|l| l == *first)).copied();
    let choice = |label: &str, color: &'static str, rgb: Option<[u8; 3]>, enabled: bool| MenuEntry::Choice {
        label: tr(label),
        enabled,
        chosen: enabled && shared == Some(color),
        rgb,
        act: Act::ColorLabel { target: target.clone(), color },
    };
    let mut items: Vec<MenuEntry> = designcraft_doc::LAYER_COLORS.iter().map(|(name, rgb)| choice(name, name, Some(*rgb), true)).collect();
    items.push(MenuEntry::Sep);
    items.push(choice("None", "none", None, true));
    items.push(choice("Use Parent Color", "parent", None, has_parent));
    let labels = MenuEntry::Sub { label: tr("Color Label"), enabled: !own.is_empty(), items };
    MenuEntry::Sub { label: tr("Page Attributes"), enabled: true, items: vec![labels] }
}

/// The entries of the menu of page `abs` in spread `si`, in InDesign's order: pages, parents, layouts and numbering,
/// spreads. `apply_parent_pages` are the 0-based pages Apply Parent to Pages… opens with when they differ from the
/// pages the other entries act on (the panel menu without a Pages panel selection).
pub(super) fn page_entries(
    app: &DesignApp,
    (doc, layouts): (&designcraft_doc::Document, &[designcraft_doc::LayoutRange]),
    selected: &[usize],
    (abs, si): (usize, usize),
    allow_delete: bool,
    apply_parent_pages: Option<Vec<usize>>,
) -> Vec<MenuEntry> {
    let lang = app.ui.language.as_str();
    let tr = |label: &str| crate::i18n::tr(lang, label).to_owned();
    let multi = selected.len() > 1 && selected.contains(&abs);
    let target_pages = if multi { selected.to_vec() } else { vec![abs] };
    let delete_pages = if allow_delete { target_pages.clone() } else { Vec::new() };
    let pages_in_spread = doc.spreads.get(si).map_or(1, |sp| sp.pages.len());
    let mut target_spreads: Vec<usize> =
        if multi { target_pages.iter().filter_map(|&p| doc.page_loc(p).map(|(s, _)| s)).collect() } else { vec![si] };
    target_spreads.sort_unstable();
    target_spreads.dedup();
    if target_spreads.is_empty() {
        target_spreads.push(si);
    }
    let multi_spreads = target_spreads.len() > 1;
    let mut entries = vec![
        MenuEntry::item(tr("Insert Pages…"), Act::InsertPages(abs)),
        MenuEntry::item(tr("Move Pages…"), Act::MovePages(target_pages.clone())),
        MenuEntry::item(tr("Move Pages to Document…"), Act::MovePagesToDocument(target_pages.clone())).enabled(app.session.documents().len() > 1),
        MenuEntry::item(
            if multi_spreads { tr("Duplicate Spreads") } else { tr("Duplicate Spread") },
            Act::DuplicateSpread { spreads: target_spreads.clone(), at_end: false },
        ),
        MenuEntry::item(
            if multi_spreads { tr("Duplicate Spreads at End of Document") } else { tr("Duplicate Spread at End of Document") },
            Act::DuplicateSpread { spreads: target_spreads.clone(), at_end: true },
        ),
        MenuEntry::item(if multi { tr("Delete Pages") } else { tr("Delete Page") }, Act::DeletePages(delete_pages)).enabled(allow_delete),
    ];
    if pages_in_spread > 1 {
        let first = doc.first_page_of_spread(si);
        let spread_pages = if allow_delete { (first..first.saturating_add(pages_in_spread)).collect() } else { Vec::new() };
        entries.push(MenuEntry::item(tr("Delete Spread"), Act::DeletePages(spread_pages)).enabled(allow_delete));
    }
    entries.push(MenuEntry::Sep);
    entries.extend(parent_entries(lang, doc, target_parent(app, doc), true));
    // Only the panel menu with no page selected gives these: a parent selected or shown then takes the label.
    let label_target = match target_parent(app, doc) {
        Some(id) if apply_parent_pages.is_some() => LabelTarget::Parent(id),
        _ => LabelTarget::Pages(target_pages.clone()),
    };
    // The panel menu without a selection takes the current spread, as the shortcut does.
    let override_pages = apply_parent_pages.is_none().then(|| target_pages.clone());
    let apply_parent_pages = apply_parent_pages.unwrap_or_else(|| target_pages.clone());
    entries.push(MenuEntry::item(tr("Apply Parent to Pages…"), Act::ApplyParent(apply_parent_pages)));
    entries.push(MenuEntry::item(tr("Override All Parent Page Items"), Act::OverrideParentItems(override_pages)));
    entries.push(MenuEntry::Sub {
        label: tr("Parent Pages"),
        enabled: true,
        items: [("layout.removeOverrides", "Remove All Local Overrides"), ("layout.detachAll", "Detach All Objects from Parent")]
            .into_iter()
            .map(|(id, label)| MenuEntry::item(tr(label), Act::PageCommand { id, page: abs }))
            .collect(),
    });
    entries.push(MenuEntry::Sep);
    entries.extend(layout_entries(lang, layouts.len(), layout_index(layouts, abs)));
    entries.push(MenuEntry::item(tr("Numbering & Section Options…"), Act::Section(abs)));
    entries.push(page_attributes(lang, doc, label_target));
    entries.push(MenuEntry::Sep);
    entries.extend(spread_rows(app, doc, (&target_pages, &target_spreads), (abs, si)));
    entries.push(MenuEntry::Sep);
    entries.push(MenuEntry::item(tr("Panel Options…"), Act::PanelOptions));
    entries
}

/// Disables what acts on a page, a spread or its layout without asking which, `reason` saying why.
pub(super) fn disable_page_rows(entries: &mut [MenuEntry], reason: &str) {
    for entry in entries {
        match entry {
            MenuEntry::Item { enabled, check, hint, act, .. } if act.needs_page() => {
                *enabled = false;
                *check = check.map(|_| Checked::Off);
                *hint = Some(reason.to_owned());
            }
            MenuEntry::Choice { enabled, chosen, act, .. } if act.needs_page() => (*enabled, *chosen) = (false, false),
            MenuEntry::Sub { enabled, items, .. } => {
                disable_page_rows(items, reason);
                let runs = |item: &MenuEntry| {
                    matches!(
                        item,
                        MenuEntry::Item { enabled: true, .. } | MenuEntry::Choice { enabled: true, .. } | MenuEntry::Sub { enabled: true, .. }
                    )
                };
                *enabled &= items.iter().any(runs);
            }
            _ => {}
        }
    }
}

/// The pages Delete Page, the first of `entries` that deletes any, acts on.
#[cfg(test)]
pub(super) fn deleted_by(entries: &[MenuEntry]) -> Vec<usize> {
    let deleted = entries.iter().find_map(|entry| match entry {
        MenuEntry::Item { act: Act::DeletePages(pages), .. } => Some(pages.clone()),
        _ => None,
    });
    deleted.unwrap()
}

/// The parents `entries`, submenus included, act on.
#[cfg(test)]
pub(super) fn parents_of(entries: &[MenuEntry]) -> Vec<SpreadId> {
    entries
        .iter()
        .flat_map(|entry| match entry {
            MenuEntry::Sub { items, .. } => parents_of(items),
            MenuEntry::Item { act, .. } | MenuEntry::Choice { act, .. } => match act {
                Act::Parent(_, id) | Act::ColorLabel { target: LabelTarget::Parent(id), .. } => vec![*id],
                _ => Vec::new(),
            },
            MenuEntry::Sep => Vec::new(),
        })
        .collect()
}
