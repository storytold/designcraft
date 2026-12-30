//! Window › Output › Preflight: whether the active document is checked and with which profile, over
//! the issues last found ([`list`]). Also the profile menu, which the
//! status bar shows too, and the steps that keep a profile in the document.

use craft_ui_widgets::buttons::{Button, IconButton};
use craft_ui_widgets::choice::Checkbox;
use craft_ui_widgets::contract::{Bind, Props as _, Show as _, ShowContainer as _, Trigger};
use craft_ui_widgets::display::{Divider, Shade, Text};
use craft_ui_widgets::menu::{Menu, MenuItem};
use craft_ui_widgets::primitives::IconSpec;
use craft_ui_widgets::style::{TypeRole, Variant};
use designcraft_doc::presets::same_name;
use designcraft_doc::{AnchoredSel, ItemId, SpreadRef};
use designcraft_engine::cmd::preflight::{Resolved, embedded, holders, readable, resolved, working_name};
use designcraft_engine::preflight_profile::{PreflightProfile, RULES};
use designcraft_engine::presets::{self, PresetKind, Source};
use serde::Deserialize as _;
use serde_json::json;

use crate::DesignApp;

mod list;

/// The panel menu's commands.
pub(crate) const OPTIONS_COMMAND: &str = "app.preflightOptions";
pub(crate) const PROFILES_COMMAND: &str = "app.defineProfiles";
pub(crate) const FOR_ALL_COMMAND: &str = "app.preflightForAll";
pub(crate) const ROW_LIMIT_COMMAND: &str = "app.preflightRowLimit";
pub(crate) const REPORT_COMMAND: &str = "app.preflightSaveReport";
pub(crate) const BEFORE_OUTPUT_COMMAND: &str = "app.preflightBeforeOutput";

pub(crate) use list::{PanelState, check_now, checked_now, dot, page_range, set_page_range};

/// Command `id` as the panel menu's row names it. The parameter tells the row from Quick Apply's pick of the same
/// command, which Quick Apply runs itself; the commands don't read it.
pub(crate) fn menu_command(id: &str) -> craft_keymap::CommandRef {
    craft_keymap::CommandRef::with_params(id, json!({"panel": "preflight"}))
}

/// The Preflight panel's own menu rows, which the dock shows on its tab strip.
pub(crate) fn menu_rows() -> Vec<craft_ui_widgets::menu::PanelRow> {
    use craft_ui_widgets::menu::PanelRow;
    [OPTIONS_COMMAND, PROFILES_COMMAND, FOR_ALL_COMMAND, ROW_LIMIT_COMMAND, REPORT_COMMAND, BEFORE_OUTPUT_COMMAND]
        .map(|id| PanelRow::Command(menu_command(id)))
        .into()
}

/// The definitions of [`menu_rows`]'s commands for the board, labelled in `lang`; the app runs them.
pub(crate) fn menu_defs(lang: &str) -> Vec<craft_keymap::CommandDef> {
    use craft_keymap::{CommandDef, CommandKind, Dispatch, Scope};
    let def = |id, label| CommandDef::new(menu_command(id), crate::i18n::tr(lang, label), Scope::app()).with_dispatch(Dispatch::App);
    vec![
        def(OPTIONS_COMMAND, "Preflight Options…"),
        def(PROFILES_COMMAND, "Define Profiles…"),
        def(FOR_ALL_COMMAND, "Enable Preflight for All Documents").with_kind(CommandKind::Toggle),
        def(ROW_LIMIT_COMMAND, "Limit Number Of Rows Per Error…"),
        def(REPORT_COMMAND, "Save Report…"),
        def(BEFORE_OUTPUT_COMMAND, "Check Before Export, Print And Package").with_kind(CommandKind::Toggle),
    ]
}

/// What the profile menu asks for.
pub(crate) enum ProfileAsk {
    Choose(String),
    /// The working profile, by this name. It is the user's; the name alone finds the document's own profile first.
    Working(String),
    Define,
}

/// The profile menu: a button named "Profile: <name>" that paints `caption`, and the profiles it
/// opens: the built-ins, the document's own, the user's, then Define Profiles….
pub(crate) fn profile_menu(app: &DesignApp, ui: &mut egui::Ui, used: &Resolved, caption: &str, salt: &str) -> Option<ProfileAsk> {
    let lang = app.ui.language.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let label = match &used.unreadable {
        Some(own) => tr("Profile: {name}; the document's profile {own} can't be read").replace("{own}", own),
        None => tr("Profile: {name}"),
    };
    let label = label.replace("{name}", &used.name);
    let opener = Button::new(label).painted(caption.to_owned()).id_salt((salt, "button")).variant(Variant::GHOST).show(ui);
    let mut ask = None;
    let _ = Menu::new(tr("Preflight Profile")).id_salt((salt, "menu")).opened_by(&opener.response, Trigger::Click).show(ui, |ui, _| {
        let listed = presets::names::<PreflightProfile>(&app.session);
        let kept = app.session.active().map(|st| st.doc.presets.get(PreflightProfile::ID)).unwrap_or_default();
        // Whether the document has a profile of that name that can be used.
        let own = |name: &str| kept.iter().find(|e| same_name(&e.name, name)).is_some_and(readable);
        // The document's copy is the one its name finds, so a user profile of that name can be chosen only as the
        // working profile.
        let working = working_name(&app.session);
        let shadowed = |l: &presets::Listed| l.source == Source::User && own(&l.name);
        for row in listed.iter().filter(|l| !shadowed(l) || same_name(&l.name, &working)) {
            let usable = row.source != Source::Document || own(&row.name);
            let shown = match row.source {
                Source::Document if !usable => tr("{name} (embedded, can't be read)").replace("{name}", &row.name),
                Source::Document => tr("{name} (embedded)").replace("{name}", &row.name),
                _ => row.name.clone(),
            };
            let checked = row.source == used.source && same_name(&row.name, &used.name);
            let salt = (row.name.as_str(), row.source == Source::Document);
            if MenuItem::new(shown).id_salt(salt).check(checked).enabled(usable).show(ui).ran {
                let ask_for = if shadowed(row) { ProfileAsk::Working } else { ProfileAsk::Choose };
                ask = Some(ask_for(row.name.clone()));
            }
        }
        Divider::horizontal().show(ui);
        if MenuItem::new(tr("Define Profiles…")).id_salt("define").show(ui).ran {
            ask = Some(ProfileAsk::Define);
        }
    });
    ask
}

/// Does what the profile menu asked for, and says a new choice.
pub(crate) fn run_profile_ask(app: &mut DesignApp, ask: ProfileAsk) {
    let said = match ask {
        ProfileAsk::Define => app.run(PROFILES_COMMAND, json!({})).map(|_| None),
        ProfileAsk::Choose(name) => app.run("preflight.setProfile", json!({"name": name})).map(|_| Some(("Profile set to {name}", name))),
        ProfileAsk::Working(name) => app.run("preflight.setProfile", json!({"name": null})).map(|_| Some(("Profile set to {name}", name))),
    };
    report(app, said);
}

/// Says a step's result: a message with `{name}` in it and the name, or the error.
fn report(app: &mut DesignApp, said: Result<Option<(&str, String)>, String>) {
    match said {
        Ok(Some((message, name))) => {
            let message = crate::i18n::tr(&app.ui.language, message).replace("{name}", &name);
            app.status_announced(message);
        }
        Ok(None) => {}
        Err(e) => app.status_announced(e),
    }
}

/// The dialogs that ask before the document's own profile is replaced or removed.
pub(crate) const REPLACE_DIALOG: &str = "preflightReplaceEmbedded";
pub(crate) const REMOVE_DIALOG: &str = "preflightRemoveEmbedded";

/// The profile the document keeps, when it is not `name`: embedding `name` would replace it.
pub(crate) fn replaced_by(app: &DesignApp, name: &str) -> Option<String> {
    let held = embedded(&app.session.active()?.doc)?;
    (!same_name(&held.name, name)).then(|| held.name.clone())
}

/// The question [`REPLACE_DIALOG`] asks.
pub(crate) fn replace_question(lang: &str, held: &str, name: &str) -> String {
    crate::i18n::tr(lang, "Replace the embedded profile '{held}' with '{name}'?").replace("{held}", held).replace("{name}", name)
}

/// The question [`REMOVE_DIALOG`] asks.
pub(crate) fn remove_question(lang: &str, name: &str) -> String {
    crate::i18n::tr(lang, "Remove the embedded profile '{name}' from this document?").replace("{name}", name)
}

/// Keeps profile `name` in the document, in place of the one it has.
pub(crate) fn embed_profile(app: &mut DesignApp, name: &str) -> Result<serde_json::Value, String> {
    let done = app.run("preflight.embed", json!({"name": name, "replace": true}));
    report(app, done.clone().map(|_| Some(("Profile {name} embedded", name.to_owned()))));
    done
}

/// Removes the profile the document keeps.
pub(crate) fn unembed_profile(app: &mut DesignApp) -> Result<serde_json::Value, String> {
    let done = app.run("preflight.unembed", json!({}));
    report(app, done.clone().map(|r| Some(("Embedded profile {name} removed", r["name"].as_str().unwrap_or_default().to_owned()))));
    done
}

/// Yes in [`REPLACE_DIALOG`] or [`REMOVE_DIALOG`]: does it to the document the question was about, or to none.
pub(crate) fn confirm_embedded(app: &mut DesignApp, d: &crate::dialogs::Dialog) -> Result<serde_json::Value, String> {
    if let Some(why) = crate::dialogs::trap_forms::elsewhere(app, d) {
        app.status_announced(why.clone());
        return Err(why);
    }
    if d.id == REPLACE_DIALOG { embed_profile(app, &d.s("name")) } else { unembed_profile(app) }
}

/// Whether the document keeps the profile in use: it is the document's own, or the user's and the same as the copy the
/// document has.
fn is_kept(app: &DesignApp, used: &Resolved) -> bool {
    let same = |held: &designcraft_doc::presets::PresetEntry| {
        same_name(&held.name, &used.name) && PreflightProfile::deserialize(&held.settings).is_ok_and(|profile| profile == used.profile)
    };
    used.source == Source::Document || app.session.active().and_then(|st| embedded(&st.doc)).is_some_and(same)
}

/// The Embed button beside the profile menu: pressed while the document keeps the profile in use, when it removes it.
/// Built-ins are never embedded.
fn embed_button(app: &mut DesignApp, ui: &mut egui::Ui, used: &Resolved) {
    let own = is_kept(app, used);
    let label = crate::i18n::tr(&app.ui.language, if own { "Remove embedded profile" } else { "Embed this profile" }).to_owned();
    let tip = if own { label.clone() } else { crate::i18n::tr(&app.ui.language, "Embed this profile in the document").to_owned() };
    let clicked = IconButton::new(IconSpec::svg(crate::icons::id("preset-save")))
        .id_salt("preflight_embed")
        .label(label)
        .tooltip(tip)
        .selected(own)
        .enabled(used.source != Source::BuiltIn && app.session.active().is_some())
        .show(ui)
        .clicked();
    if !clicked {
        return;
    }
    if own {
        // The button removes the embedded profile; an entry an older file carries beside it is not it.
        let held = app.session.active().and_then(|st| embedded(&st.doc)).map(|e| e.name.clone());
        app.ui.dialog = held.map(|name| crate::dialogs::trap_forms::bound(app, REMOVE_DIALOG, json!({"name": name})));
    } else if let Some(held) = replaced_by(app, &used.name) {
        app.ui.dialog = Some(crate::dialogs::trap_forms::bound(app, REPLACE_DIALOG, json!({"name": used.name, "held": held})));
    } else {
        let _ = embed_profile(app, &used.name);
    }
}

/// What the profile in use leaves unsaid by the issue list: a chosen profile that is not there or
/// can't be read, one that checks nothing, rules only Preflight Document checks.
fn profile_notes(app: &DesignApp, used: &Resolved) -> Vec<String> {
    let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_owned();
    let mut out = Vec::new();
    if let Some(name) = &used.unreadable {
        let note =
            tr("The document's profile '{name}' can't be read: it may come from a newer DesignCraft. It stays in the document; using {working}");
        out.push(note.replace("{name}", name).replace("{working}", &used.name));
    }
    if let Some(missing) = &used.missing {
        out.push(tr("Profile '{name}' not found; using {working}").replace("{name}", missing).replace("{working}", &used.name));
    }
    if used.profile.rules_on().0 == 0 {
        out.push(tr("All checks are off in {name}").replace("{name}", &used.name));
    }
    let unchecked: Vec<String> = RULES.iter().filter(|d| !d.live && used.profile.on(d.rule)).map(|d| tr(d.label)).collect();
    if !unchecked.is_empty() {
        out.push(tr("Not checked live: {rules}").replace("{rules}", &unchecked.join(", ")));
    }
    out
}

/// Goes to a Preflight issue: shows its page, or the parent its object is on, and selects the object.
pub(crate) fn preflight_go_to(app: &mut DesignApp, issue: &designcraft_engine::cmd::preflight::Issue) {
    crate::canvas::hidden::action(app, "", |app| {
        let held_by = app.session.active().zip(issue.item).map(|(st, id)| holders(&st.doc, &app.session.cache, ItemId(id))).unwrap_or_default();
        // Showing or leaving the parents drops the selection, so either comes before it.
        let parent = parent_of(app, &held_by);
        if let Some(label) = parent.and_then(|id| crate::canvas::show_parent(app, id)) {
            let said = crate::i18n::tr(&app.ui.language, "Editing parent {label}").replace("{label}", &label);
            app.status_announced(said);
        }
        let editing_parents = |app: &DesignApp| app.session.active().is_some_and(|st| st.editing_parents);
        let page = issue.page.filter(|_| parent.is_none());
        let leaves_parents = page.is_some() && editing_parents(app);
        if leaves_parents && let Some(p) = page {
            crate::canvas::show_page(app, p);
            // The page is on a hidden spread: the alert asks first.
            if editing_parents(app) {
                return;
            }
        }
        select_first(app, &held_by);
        if let Some(p) = page.filter(|_| !leaves_parents) {
            crate::canvas::go_to_page(app, p);
        }
    });
}

/// The parent that shows the last of `held_by`, the one on a spread.
fn parent_of(app: &DesignApp, held_by: &[ItemId]) -> Option<designcraft_doc::SpreadId> {
    let doc = &app.session.active()?.doc;
    let SpreadRef::Parent(at) = doc.find(*held_by.last()?)?.spread else { return None };
    doc.parents.get(at).map(|parent| parent.id)
}

/// Selects the first of `held_by`, an object and what holds it, that can be selected.
fn select_first(app: &mut DesignApp, held_by: &[ItemId]) {
    for id in held_by {
        if app.session.active().is_some_and(|st| st.doc.find(*id).is_some()) {
            let _ = app.run("selection.set", json!({"ids": [id.0]}));
            return;
        }
        if let Some(sel) = anchored(app, *id)
            && app.run("anchored.select", designcraft_tools::anchored::params(sel)).is_ok()
        {
            return;
        }
    }
    // It is gone, or no frame shows it.
    if !held_by.is_empty() {
        let _ = app.run("selection.set", json!({"ids": []}));
    }
}

/// The anchored object that is or holds `id`, where the canvas shows one that can be selected.
fn anchored(app: &DesignApp, id: ItemId) -> Option<AnchoredSel> {
    let st = app.session.active()?;
    let story = st.doc.anchored_items().into_iter().find(|(_, it)| it.id == id)?.0;
    let placed = designcraft_tools::anchored::placed(&st.doc, &app.session.cache, &st.canvas_layout(), Some(story));
    let holds = |sel: &AnchoredSel| {
        let mut found = false;
        if let Some(object) = sel.object(&st.doc) {
            object.item.walk(&mut |it| found |= it.id == id);
        }
        found
    };
    placed.into_iter().map(|placed| placed.sel).find(holds)
}

/// The panel's body.
pub fn preflight_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
    let used = resolved(&app.session);
    ui.horizontal(|ui| {
        let live = crate::preflight_worker::live(app);
        let on_out = Checkbox::new(Bind::given(live))
            .id_salt("preflight_on")
            .label(crate::i18n::tr(&app.ui.language, "On").to_owned())
            .description(crate::i18n::tr(&app.ui.language, "Check this document while it is edited").to_owned())
            .enabled(app.session.active().is_some())
            .show(ui);
        if let Some(next) = on_out.events.committed().copied().filter(|next| *next != live) {
            let _ = app.run("preflight.setOn", json!({"on": next}));
        }
        if app.session.active().is_some() {
            let caption = format!("{} ▾", used.name);
            if let Some(ask) = profile_menu(app, ui, &used, &caption, "preflight_profile") {
                run_profile_ask(app, ask);
            }
            embed_button(app, ui, &used);
        }
    });
    for note in profile_notes(app, &used) {
        Text::new(note).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
    }
    ui.add_space(4.0);
    list::show(app, ui);
}

#[cfg(test)]
mod ui_preflight_navigation_tests {
    use super::*;
    use designcraft_doc::{Document, ItemId, Selection};
    use designcraft_engine::cmd::preflight::Issue;
    use egui::accesskit::Role;
    use egui::{Event, Key, Modifiers, PointerButton, vec2};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use std::sync::Arc;

    type History = Vec<(String, Arc<Document>, Selection)>;
    struct QuietDoc {
        uid: u64,
        epoch: u64,
        document: Arc<Document>,
        saved: Arc<Document>,
        undo: History,
        redo: History,
        saved_revision: u64,
        history_limit: usize,
        dirty: bool,
        selection: Selection,
    }

    fn quiet(app: &DesignApp) -> Vec<QuietDoc> {
        let history = |entries: &[designcraft_engine::HistoryEntry]| -> History {
            entries.iter().map(|entry| (entry.label.clone(), entry.doc.clone(), entry.selection.clone())).collect()
        };
        app.session
            .documents()
            .iter()
            .map(|st| QuietDoc {
                uid: st.uid,
                epoch: st.identity_epoch,
                document: Arc::clone(&st.doc),
                saved: Arc::clone(&st.saved_doc),
                undo: history(&st.history.undo),
                redo: history(&st.history.redo),
                saved_revision: st.saved_revision,
                history_limit: st.history.limit,
                dirty: st.is_dirty(),
                selection: st.selection.clone(),
            })
            .collect()
    }

    fn assert_quiet(app: &DesignApp, before: &[QuietDoc], navigation_uid: Option<u64>) {
        let now = quiet(app);
        assert_eq!(now.len(), before.len());
        for (now, before) in now.iter().zip(before) {
            assert_eq!(
                (now.uid, now.epoch, now.saved_revision, now.history_limit, now.dirty),
                (before.uid, before.epoch, before.saved_revision, before.history_limit, before.dirty)
            );
            assert!(Arc::ptr_eq(&now.document, &before.document), "navigation preserves each document allocation");
            assert!(Arc::ptr_eq(&now.saved, &before.saved), "navigation preserves each saved allocation");
            assert_eq!(now.document.as_ref(), before.document.as_ref());
            assert_eq!(now.saved.as_ref(), before.saved.as_ref());
            assert_eq!(now.undo, before.undo);
            assert_eq!(now.redo, before.redo);
            if Some(now.uid) != navigation_uid {
                assert_eq!(now.selection, before.selection, "another document is not a navigation target");
            }
        }
    }

    fn fixture() -> (DesignApp, Vec<u64>) {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 3, "facingPages": false})).unwrap();
        let mut items = Vec::new();
        for page in 0..3 {
            let spread = app.session.active().unwrap().doc.page_loc(page).unwrap().0;
            let text = if page == 2 { String::new() } else { "Words that do not fit the frame. ".repeat(40) };
            let result = app.run("frame.create", json!({"spread": spread, "rect": [72, 72, 200, 100], "content": "text", "text": text})).unwrap();
            items.push(result["id"].as_u64().unwrap());
        }
        app.run("selection.set", json!({"ids": []})).unwrap();
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0)));
        app.view_mut().unwrap().zoom = 1.0;
        (app, items)
    }

    fn issue(app: &mut DesignApp, ctx: &egui::Context, item: u64, kind: &str) -> Issue {
        // This official test path executes the REAL check_document inline once per state.
        // No injected issues, invented worker result or claim about background-thread completion.
        crate::preflight_worker::issues(app, ctx).unwrap().iter().find(|issue| issue.item == Some(item) && issue.kind == kind).unwrap().clone()
    }

    fn name(app: &DesignApp, issue: &Issue) -> String {
        let place = issue.page.map(|p| app.session.page_label(p));
        list::row_name(&app.ui.language, issue, place.as_deref())
    }

    fn harness(mut app: DesignApp) -> Harness<'static, DesignApp> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(640.0, 700.0)).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                preflight_panel(app, ui);
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 3);
        h
    }

    fn frame(h: &mut Harness<'_, DesignApp>, event: Option<Event>) {
        let mut raw = std::mem::take(h.input_mut());
        if let Some(event) = event {
            raw.events.push(event);
        }
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn idle(h: &mut Harness<'_, DesignApp>, count: usize) {
        for _ in 0..count {
            frame(h, None);
        }
    }
    fn pointer(h: &mut Harness<'_, DesignApp>, pos: egui::Pos2, pressed: bool) {
        frame(h, Some(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }));
    }
    fn click(h: &mut Harness<'_, DesignApp>, role: Role, label: &str) {
        let pos = h.get_by_role_and_label(role, label).rect().center();
        frame(h, Some(Event::PointerMoved(pos)));
        pointer(h, pos, true);
        pointer(h, pos, false);
        idle(h, 3);
    }
    fn key_event(h: &mut Harness<'_, DesignApp>, key: Key, pressed: bool) {
        frame(h, Some(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }));
    }
    fn key(h: &mut Harness<'_, DesignApp>, key: Key) {
        key_event(h, key, true);
        key_event(h, key, false);
        idle(h, 3);
    }
    /// Tab to the tree, which is one stop, then Down to the row.
    fn keys_to(h: &mut Harness<'_, DesignApp>, label: &str) {
        let mut came_by = Vec::new();
        let mut note = |h: &Harness<'_, DesignApp>| {
            came_by.push(
                h.query_all_by(|n| n.is_focused())
                    .map(|n| format!("{:?} {:?}", n.accesskit_node().role(), n.accesskit_node().label()))
                    .collect::<Vec<_>>(),
            );
        };
        for _ in 0..12 {
            let list = h.get_by_role_and_label(Role::List, "Preflight issues").is_focused();
            if list || h.query_all_by_role(Role::TreeItem).any(|n| n.is_focused()) {
                break;
            }
            key(h, Key::Tab);
            note(h);
        }
        key(h, Key::Home);
        for _ in 0..12 {
            if h.get_by_role_and_label(Role::TreeItem, label).is_focused() {
                return;
            }
            key(h, Key::ArrowDown);
            note(h);
        }
        panic!("the keys never reach {label}: {came_by:#?}");
    }
    fn issue_rows(h: &Harness<'_, DesignApp>) -> usize {
        h.query_all_by_role(Role::TreeItem).count()
    }
    fn one_row(h: &Harness<'_, DesignApp>, label: &str) {
        assert_eq!(h.get_all_by_role_and_label(Role::TreeItem, label).count(), 1, "one row has the complete name");
    }

    fn assert_navigation(h: &Harness<'_, DesignApp>, item: u64, page: usize, before: &[QuietDoc], journal_len: usize) {
        let app = h.state();
        let st = app.session.active().unwrap();
        assert_eq!(st.selection.items, vec![ItemId(item)]);
        assert_eq!(crate::canvas::current_page(app), Some(page));
        assert_eq!(app.session.journal.len(), journal_len + 1, "exactly one real selection command");
        assert_eq!(app.session.journal.last(), Some(&("selection.set".to_owned(), json!({"ids": [item]}))));
        assert_quiet(app, before, Some(st.uid));
    }

    fn issue_of(item: u64, page: Option<usize>) -> Issue {
        Issue { severity: "error", category: "links", rule: "missing", kind: "missingLink", message: String::new(), item: Some(item), page }
    }

    /// An issue of an anchored object, or of one inside it, selects that object. One that can't be selected gives the
    /// frame that shows it.
    #[test]
    fn preflight_goes_to_an_anchored_object_or_the_frame_that_holds_it() {
        let (mut app, items) = fixture();
        let boxes: Vec<u64> =
            [0, 60].map(|x| app.run("frame.create", json!({"rect": [x, 300, x + 20, 310]})).unwrap()["id"].as_u64().unwrap()).into();
        let group = app.run("object.group", json!({"ids": boxes})).unwrap()["id"].as_u64().unwrap();
        let story = app.session.active().unwrap().doc.item(ItemId(items[1])).unwrap().text_frame().unwrap().story;
        app.run("anchored.insert", json!({"ids": [group], "story": story.0, "pos": 5})).unwrap();
        for item in [group, boxes[1]] {
            app.run("selection.set", json!({"ids": []})).unwrap();
            crate::canvas::go_to_page(&mut app, 0);
            preflight_go_to(&mut app, &issue_of(item, Some(1)));
            let selected = app.session.active().unwrap().selection.anchored;
            assert_eq!(selected, Some(AnchoredSel { story, index: 0, cell: None }), "item {item}");
            assert_eq!(crate::canvas::current_page(&app), Some(1));
        }
        let st = app.session.active_mut().unwrap();
        let held = Arc::make_mut(&mut st.doc).anchored_scope_mut(ItemId(group)).unwrap();
        Arc::make_mut(&mut held.objects[0]).item.locked = true;
        st.bump_revision();
        preflight_go_to(&mut app, &issue_of(boxes[1], Some(1)));
        let selection = &app.session.active().unwrap().selection;
        assert_eq!((selection.items.as_slice(), selection.anchored), ([ItemId(items[1])].as_slice(), None));
    }

    /// An issue on a parent page shows that parent with the object selected; the next one on a page goes back to the
    /// pages.
    #[test]
    fn preflight_goes_to_a_parent_page_and_back() {
        let (mut app, items) = fixture();
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        let on_b = app.run("frame.create", json!({"spread": {"kind": "parent", "index": 1}, "rect": [72, 72, 200, 100]})).unwrap()["id"].clone();
        app.run("layout.parents.edit", json!({"on": false})).unwrap();
        for _ in 0..2 {
            preflight_go_to(&mut app, &issue_of(on_b.as_u64().unwrap(), None));
            assert_eq!(crate::canvas::current_spread(&app), Some(SpreadRef::Parent(1)));
            let st = app.session.active().unwrap();
            assert!(st.editing_parents);
            assert_eq!(st.selection.items, [ItemId(on_b.as_u64().unwrap())]);

            preflight_go_to(&mut app, &issue_of(items[2], Some(2)));
            assert_eq!(crate::canvas::current_page(&app), Some(2));
            let st = app.session.active().unwrap();
            assert!(!st.editing_parents);
            assert_eq!(st.selection.items, [ItemId(items[2])]);
        }
    }

    /// Whether each open document keeps a profile.
    fn keeping(app: &DesignApp) -> Vec<bool> {
        app.session.documents().iter().map(|st| embedded(&st.doc).is_some()).collect()
    }

    /// The question about a document's profile is not answered for another document that is active by then.
    #[test]
    fn removing_the_embedded_profile_touches_only_the_document_it_was_asked_for() {
        let (mut app, _) = fixture();
        app.run("preset.save", json!({"kind": "preflight", "name": "Proof", "settings": {}})).unwrap();
        app.run("preflight.embed", json!({"name": "Proof"})).unwrap();
        app.run("preflight.setProfile", json!({"name": "Proof"})).unwrap();
        let mut h = harness(app);
        for other in [true, false] {
            click(&mut h, Role::Button, "Remove embedded profile");
            assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some(REMOVE_DIALOG));
            if other {
                h.state_mut().run("file.new", json!({})).unwrap();
                h.state_mut().run("preflight.embed", json!({"name": "Proof"})).unwrap();
            }
            assert_eq!(crate::dialogs::confirm(h.state_mut()).is_err(), other);
            assert!(h.state().ui.dialog.is_none());
            assert_eq!(keeping(h.state()), [other, true]);
            h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
            idle(&mut h, 3);
        }
    }

    /// With the working profile in use and a copy of its name in the document, the menu lists both and marks the one in
    /// use, and the button beside it says whether that one is what the document keeps.
    #[test]
    fn the_profile_menu_tells_the_working_profile_from_the_embedded_copy() {
        let (mut app, _) = fixture();
        let proof = |on: bool| json!({"kind": "preflight", "name": "Proof", "settings": {"text": {"overset": {"on": on}}}, "replace": true});
        app.run("preset.save", proof(false)).unwrap();
        app.run("preflight.options", json!({"workingProfile": "Proof"})).unwrap();
        app.run("preflight.embed", json!({"name": "Proof"})).unwrap();
        let mut h = harness(app);
        let button = |h: &Harness<'_, DesignApp>, label: &str| h.query_by_role_and_label(Role::Button, label).is_some();
        assert!(button(&h, "Remove embedded profile"));
        h.state_mut().run("preset.save", proof(true)).unwrap();
        idle(&mut h, 3);
        assert!(button(&h, "Embed this profile"), "the copy has other rules");

        let checked = |h: &Harness<'_, DesignApp>, label: &str| {
            let row = h.query_all_by(|n| n.label().as_deref() == Some(label)).next().unwrap_or_else(|| panic!("no row {label}"));
            row.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
        };
        let (own, embedded_copy) = ("Proof", "Proof (embedded)");
        for (now, other, source) in [(own, embedded_copy, Source::Document), (embedded_copy, own, Source::User)] {
            click(&mut h, Role::Button, "Profile: Proof");
            assert!(checked(&h, now) && !checked(&h, other), "{now} is in use");
            let row = h.query_all_by(|n| n.label().as_deref() == Some(other)).next().unwrap().rect().center();
            frame(&mut h, Some(Event::PointerMoved(row)));
            pointer(&mut h, row, true);
            pointer(&mut h, row, false);
            idle(&mut h, 3);
            assert_eq!(resolved(&h.state().session).source, source);
        }
    }

    /// The menu chooses the profile the document is checked with, and the button beside it keeps that profile in the
    /// document, then offers to remove it.
    #[test]
    fn ui_preflight_profile_menu_and_embed_button_act_on_the_document() {
        use egui::accesskit::Role;
        let (mut app, _) = fixture();
        let quiet = json!({"text": {"overset": {"on": false}}});
        app.run("preset.save", json!({"kind": "preflight", "name": "Proof", "settings": quiet})).unwrap();
        let mut h = harness(app);
        let embed =
            |h: &Harness<'_, DesignApp>, label: &str| h.query_by_role_and_label(Role::Button, label).map(|n| n.accesskit_node().is_disabled());
        assert_eq!(embed(&h, "Embed this profile"), Some(true), "a built-in is not embedded");
        click(&mut h, Role::Button, "Profile: [Basic]");
        let row = h.query_all_by(|n| n.label().as_deref() == Some("Proof")).next().expect("the user profile's row").rect().center();
        frame(&mut h, Some(Event::PointerMoved(row)));
        pointer(&mut h, row, true);
        pointer(&mut h, row, false);
        idle(&mut h, 3);
        assert_eq!(resolved(&h.state().session).name, "Proof");
        assert!(h.query_all_by(|n| n.label().is_some_and(|l| l.contains("Overset"))).next().is_none(), "the profile's rules are in force");
        click(&mut h, Role::Button, "Embed this profile");
        assert_eq!(resolved(&h.state().session).source, Source::Document);
        assert_eq!(embed(&h, "Remove embedded profile"), Some(false));
    }

    #[test]
    fn ui_preflight_pointer_targets_duplicate_messages_on_distinct_pages_without_editing() {
        let (mut app, items) = fixture();
        let ctx = egui::Context::default();
        let a = issue(&mut app, &ctx, items[0], "overset");
        let b = issue(&mut app, &ctx, items[1], "overset");
        assert_eq!(a.message, b.message, "fixture exercises duplicate real messages");
        assert_eq!((a.page, b.page), (Some(0), Some(1)));
        let names = [name(&app, &a), name(&app, &b)];
        assert_ne!(names[0], names[1]);
        let mut h = harness(app);
        let before = quiet(h.state());
        for (at, page) in [(1, 1), (0, 0)] {
            one_row(&h, &names[at]);
            let journal = h.state().session.journal.len();
            click(&mut h, Role::TreeItem, &names[at]);
            assert_navigation(&h, items[at], page, &before, journal);
            let after = h.state().session.journal.clone();
            idle(&mut h, 3);
            assert_eq!(h.state().session.journal, after, "idle never repeats navigation");
        }
    }

    #[test]
    fn ui_preflight_natural_keys_enter_and_space_target_actual_error_and_warning() {
        let (mut app, items) = fixture();
        let ctx = egui::Context::default();
        let error = issue(&mut app, &ctx, items[1], "overset");
        let warning = issue(&mut app, &ctx, items[2], "emptyText");
        assert_eq!((error.severity, warning.severity), ("error", "warning"));
        let targets = [(name(&app, &error), items[1], 1, Key::Enter), (name(&app, &warning), items[2], 2, Key::Space)];
        let mut h = harness(app);
        let before = quiet(h.state());
        for (label, item, page, activate) in targets {
            one_row(&h, &label);
            let journal = h.state().session.journal.clone();
            let selection = h.state().session.active().unwrap().selection.clone();
            keys_to(&mut h, &label);
            assert_eq!(h.state().session.journal, journal, "moving to a row does not go to it");
            assert_eq!(h.state().session.active().unwrap().selection, selection);
            let focused = h.get_by_role_and_label(Role::TreeItem, &label).accesskit_node().id();
            let actual_focus: Vec<_> = h.query_all_by(|n| n.is_focused()).map(|n| n.accesskit_node().id()).collect();
            assert_eq!(actual_focus, vec![focused], "one actual AX-focused issue stop before activation");
            key(&mut h, activate);
            assert_navigation(&h, item, page, &before, journal.len());
        }
    }

    #[test]
    fn ui_preflight_status_line_counts_one_of_each_in_the_singular() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 1})).unwrap();
        for (rect, text) in [([72, 72, 200, 100], "Words that do not fit the frame. ".repeat(40)), ([72, 400, 200, 500], String::new())] {
            app.run("frame.create", json!({"rect": rect, "content": "text", "text": text})).unwrap();
        }
        assert!(harness(app).query_by_label("1 error, 1 warning").is_some());
    }

    #[test]
    fn ui_preflight_status_counts_and_no_document_remain_real() {
        let (mut app, items) = fixture();
        let ctx = egui::Context::default();
        let found = crate::preflight_worker::issues(&mut app, &ctx).unwrap();
        let errors = found.iter().filter(|i| i.severity == "error").count();
        let status = format!(
            "{}, {}",
            crate::i18n::count_label(&app.ui.language, "errors", errors),
            crate::i18n::count_label(&app.ui.language, "warnings", found.len() - errors)
        );
        assert!(errors >= 2 && found.len() - errors >= 1);
        let warning = issue(&mut app, &ctx, items[2], "emptyText");
        let label = name(&app, &warning);
        let mut h = harness(app);
        assert!(h.query_by_label(&status).is_some());
        let before = quiet(h.state());
        let journal = h.state().session.journal.len();
        click(&mut h, Role::TreeItem, &label);
        assert_navigation(&h, items[2], 2, &before, journal);
        h.state_mut().run("file.new", json!({"title": "Clean Preflight"})).unwrap();
        idle(&mut h, 3);
        assert!(h.query_by_label("No errors").is_some());
        assert_eq!(issue_rows(&h), 0);
        while !h.state().session.documents().is_empty() {
            h.state_mut().session.execute("file.close", &json!({"force": true})).unwrap();
        }
        let journal = h.state().session.journal.clone();
        idle(&mut h, 3);
        assert!(h.query_by_label("No errors").is_some());
        assert_eq!(issue_rows(&h), 0);
        assert_eq!(h.state().session.journal, journal);
    }

    #[test]
    fn ui_preflight_held_pointer_cannot_follow_switched_replaced_or_closed_document_and_recovers() {
        for change in ["switch", "replace", "close"] {
            let (mut app, items) = fixture();
            let ctx = egui::Context::default();
            let target = issue(&mut app, &ctx, items[1], "overset");
            let label = name(&app, &target);
            let mut h = harness(app);
            let pos = h.get_by_role_and_label(Role::TreeItem, &label).rect().center();
            frame(&mut h, Some(Event::PointerMoved(pos)));
            pointer(&mut h, pos, true);
            let old_uid = h.state().session.active().unwrap().uid;
            let old_epoch = h.state().session.active().unwrap().identity_epoch;
            if change == "switch" {
                // The new document repeats the REAL item IDs/message/page: uid, not a row index,
                // distinguishes its actions from the old press.
                let doc = h.state().session.active().unwrap().doc.as_ref().clone();
                h.state_mut().run("file.new", json!({})).unwrap();
                let current = h.state_mut().session.active_mut().unwrap();
                current.doc = Arc::new(doc);
                current.bump_revision();
            } else if change == "replace" {
                let doc = h.state().session.active().unwrap().doc.as_ref().clone();
                let mut replacement = designcraft_engine::DocState::new(doc, None);
                replacement.uid = old_uid;
                assert_ne!(replacement.identity_epoch, old_epoch);
                *h.state_mut().session.active_mut().unwrap() = replacement;
            } else {
                h.state_mut().session.execute("file.close", &json!({"force": true})).unwrap();
            }
            frame(&mut h, None);
            let before = quiet(h.state());
            let journal = h.state().session.journal.clone();
            pointer(&mut h, pos, false);
            idle(&mut h, 3);
            assert_eq!(h.state().session.journal, journal, "old release cannot navigate a new incarnation or absent document: {change}");
            assert_quiet(h.state(), &before, None);
            if change == "close" {
                continue;
            }
            let current = issue(h.state_mut(), &ctx, items[1], "overset");
            let fresh = name(h.state(), &current);
            let journal = h.state().session.journal.len();
            click(&mut h, Role::TreeItem, &fresh);
            assert_navigation(&h, items[1], 1, &before, journal);
        }
    }

    #[test]
    fn ui_preflight_held_enter_cannot_follow_document_switch_and_fresh_keyboard_recovers() {
        let (mut app, items) = fixture();
        let ctx = egui::Context::default();
        let target = issue(&mut app, &ctx, items[0], "overset");
        let label = name(&app, &target);
        let mut h = harness(app);
        keys_to(&mut h, &label);
        key_event(&mut h, Key::Enter, true);
        let doc = h.state().session.active().unwrap().doc.as_ref().clone();
        h.state_mut().run("file.new", json!({})).unwrap();
        let current = h.state_mut().session.active_mut().unwrap();
        current.doc = Arc::new(doc);
        current.bump_revision();
        frame(&mut h, None);
        let before = quiet(h.state());
        let journal = h.state().session.journal.clone();
        key_event(&mut h, Key::Enter, false);
        idle(&mut h, 3);
        assert_eq!(h.state().session.journal, journal, "held Enter cannot retarget the new document");
        assert_quiet(h.state(), &before, None);
        keys_to(&mut h, &label);
        let journal = h.state().session.journal.len();
        key(&mut h, Key::Enter);
        assert_navigation(&h, items[0], 0, &before, journal);
    }

    #[test]
    fn ui_preflight_held_pointer_drops_removed_issue_then_fresh_target_recovers() {
        let (mut app, items) = fixture();
        let ctx = egui::Context::default();
        let old = issue(&mut app, &ctx, items[1], "overset");
        let old_label = name(&app, &old);
        let mut h = harness(app);
        let pos = h.get_by_role_and_label(Role::TreeItem, &old_label).rect().center();
        frame(&mut h, Some(Event::PointerMoved(pos)));
        pointer(&mut h, pos, true);
        h.state_mut().run("selection.set", json!({"ids": [items[1]]})).unwrap();
        h.state_mut().run("edit.clear", json!({})).unwrap();
        frame(&mut h, None);
        assert!(h.query_by_role_and_label(Role::TreeItem, &old_label).is_none());
        let before = quiet(h.state());
        let journal = h.state().session.journal.clone();
        pointer(&mut h, pos, false);
        idle(&mut h, 3);
        assert_eq!(h.state().session.journal, journal, "the old press cannot follow the row now occupying that position");
        assert_quiet(h.state(), &before, None);
        let fresh = issue(h.state_mut(), &ctx, items[0], "overset");
        let fresh_label = name(h.state(), &fresh);
        let journal = h.state().session.journal.len();
        click(&mut h, Role::TreeItem, &fresh_label);
        assert_navigation(&h, items[0], 0, &before, journal);
    }

    #[test]
    fn ui_preflight_whole_app_parent_opens_real_panel_and_navigates_exact_issue() {
        let (mut app, items) = fixture();
        let ctx = egui::Context::default();
        let target = issue(&mut app, &ctx, items[1], "overset");
        let label = name(&app, &target);
        let mut h = crate::test_window::open(app, vec2(1300.0, 850.0));
        let ctx = h.ctx.clone();
        h.state_mut().app.install_framework(&ctx);
        h.state_mut().app.run("window.panel", json!({"panel": "preflight"})).unwrap();
        fn step(h: &mut Harness<'_, crate::test_window::Window>, event: Option<Event>) {
            let mut raw = std::mem::take(h.input_mut());
            if let Some(event) = event {
                raw.events.push(event);
            }
            let ctx = h.ctx.clone();
            h.state_mut().app.raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.step();
        }
        for _ in 0..3 {
            step(&mut h, None);
        }
        assert_eq!(h.get_all_by_role_and_label(Role::TreeItem, &label).count(), 1);
        let before = quiet(&h.state().app);
        let journal = h.state().app.session.journal.len();
        let pos = h.get_by_role_and_label(Role::TreeItem, &label).rect().center();
        step(&mut h, Some(Event::PointerMoved(pos)));
        for pressed in [true, false] {
            step(&mut h, Some(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }));
        }
        for _ in 0..3 {
            step(&mut h, None);
        }
        let app = &h.state().app;
        assert_eq!(app.session.active().unwrap().selection.items, vec![ItemId(items[1])]);
        assert_eq!(crate::canvas::current_page(app), Some(1));
        assert_eq!(app.session.journal.len(), journal + 1);
        assert_eq!(app.session.journal.last(), Some(&("selection.set".to_owned(), json!({"ids": [items[1]]}))));
        assert_quiet(app, &before, Some(app.session.active().unwrap().uid));
        let journal = app.session.journal.clone();
        for _ in 0..3 {
            step(&mut h, None);
        }
        assert_eq!(h.state().app.session.journal, journal);
    }

    /// Left closes the focused category and keeps its count, also over a visit to another document; Right opens it.
    #[test]
    fn ui_preflight_a_category_closes_and_opens_by_key_and_stays_so_per_document() {
        let (mut app, items) = fixture();
        let ctx = egui::Context::default();
        let row = issue(&mut app, &ctx, items[2], "emptyText");
        let row = name(&app, &row);
        let mut h = harness(app);
        let category = "Text (3)";
        keys_to(&mut h, category);
        key(&mut h, Key::ArrowLeft);
        assert!(h.query_by_role_and_label(Role::TreeItem, &row).is_none());
        h.state_mut().run("file.new", json!({})).unwrap();
        idle(&mut h, 3);
        h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
        idle(&mut h, 3);
        one_row(&h, category);
        assert!(h.query_by_role_and_label(Role::TreeItem, &row).is_none(), "it is still closed");
        keys_to(&mut h, category);
        key(&mut h, Key::ArrowRight);
        one_row(&h, &row);
    }

    /// The line under a cut kind can't be the current row, so the key that reaches the issue above it brings it into view.
    /// The kind's own row describes itself with the same words.
    #[test]
    fn ui_preflight_keys_bring_the_more_not_shown_line_into_view() {
        const LIMIT: u32 = 20;
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 1})).unwrap();
        for n in 0..LIMIT + 3 {
            let (x, y) = (40 + n % 5 * 100, 40 + n / 5 * 100);
            app.run("frame.create", json!({"rect": [x, y, x + 60, y + 60], "content": "text", "text": ""})).unwrap();
        }
        app.session.prefs.preflight.row_limit = Some(LIMIT);
        let mut h = harness(app);
        let words = "3 more not shown. Raise the limit or filter pages to see them.";
        let in_view = |h: &Harness<'_, DesignApp>| {
            let list = h.get_by_role_and_label(Role::List, "Preflight issues").rect().expand(0.5);
            h.query_by_role_and_label(Role::TreeItem, words).is_some_and(|line| list.contains_rect(line.rect()))
        };
        let current = |h: &Harness<'_, DesignApp>| {
            let row = h.query_all_by_role(Role::TreeItem).find(|n| n.is_focused()).expect("a current row");
            row.accesskit_node().label().unwrap_or_default()
        };
        keys_to(&mut h, "Text (20+)");
        assert!(!in_view(&h));
        assert!(h.query_all_by_role(Role::TreeItem).any(|n| n.accesskit_node().description().as_deref() == Some(words)));

        key(&mut h, Key::End);
        assert!(in_view(&h), "End");
        let last = current(&h);
        assert_ne!(last, words);
        key(&mut h, Key::ArrowUp);
        assert!(![last.as_str(), words].contains(&current(&h).as_str()), "Up goes on from the last issue");

        key(&mut h, Key::Home);
        assert!(!in_view(&h));
        // Past the category's and the kind's rows.
        for _ in 0..LIMIT + 1 {
            key(&mut h, Key::ArrowDown);
        }
        assert_eq!(current(&h), last);
        assert!(in_view(&h), "Down");
    }

    /// The Pages field limits the rows; text that names no page keeps the last range and says so.
    #[test]
    fn ui_preflight_page_range_limits_the_rows_and_survives_a_bad_one() {
        let (mut app, items) = fixture();
        let ctx = egui::Context::default();
        let rows = [(0, "overset"), (1, "overset"), (2, "emptyText")].map(|(at, kind)| {
            let found = issue(&mut app, &ctx, items[at], kind);
            name(&app, &found)
        });
        let mut h = harness(app);
        let shown = |h: &Harness<'_, DesignApp>| rows.each_ref().map(|row| h.query_by_role_and_label(Role::TreeItem, row).is_some());
        h.state_mut().run("app.preflightPageRange", json!({"text": "1, 3"})).unwrap();
        idle(&mut h, 3);
        assert_eq!(shown(&h), [true, false, true]);
        for bad in ["abc", "99"] {
            assert!(h.state_mut().run("app.preflightPageRange", json!({"text": bad})).is_err());
            let why = format!("Page range not understood: {bad}");
            idle(&mut h, 1);
            assert!(h.query_by_role_and_label(Role::Status, &why).is_some(), "{bad} is announced");
            idle(&mut h, 2);
            assert_eq!(shown(&h), [true, false, true], "{bad}");
            assert_eq!(h.query_all_by_role_and_label(Role::Label, &why).count(), 1, "{bad}");
        }
        h.state_mut().run("app.preflightPageRange", json!({"text": ""})).unwrap();
        idle(&mut h, 3);
        assert_eq!(shown(&h), [true, true, true]);
    }
}
