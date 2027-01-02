use super::{DesignApp, json, panels};

/// The widest a document tab grows, which the tab tests hold the tab strip to.
#[cfg(test)]
pub(super) const DOC_TAB_MAX_W: f32 = 260.0;

/// Draw bounded document tabs with active, dirty, preview and zoom state, plus activation and close actions.
pub fn doc_tabs(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::doc_tabs(app, ui);
}

/// Show the Preflight panel. An open Preflight flyout stays: `window.panel` would close it.
fn show_preflight(app: &mut DesignApp) {
    if app.ui.docking_flyout.as_deref() != Some("preflight")
        && let Err(e) = app.run("window.panel", json!({"panel": "preflight"}))
    {
        app.status(e);
    }
}

pub fn status_bar(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::status_bar(app, ui);
}

/// The document tabs and the status bar on the framework's components: the same commands, the same page box and
/// Preflight menu, and the same refusal to run anything for a click that a longer press turns into something else.
mod framework {
    use super::{DesignApp, json, panels};
    use crate::canvas::PageBox;
    use craft_behavior::{DisplayOrder, ItemSource, Selection};
    use craft_ui_widgets::bars::{Bar, BarKind};
    use craft_ui_widgets::buttons::{Button, IconButton};
    use craft_ui_widgets::contract::{
        Bind, CollectionEvent, Entry, PopupKind, Props as _, Show as _, ShowCollection as _, ShowContainer as _, Sizing, Trigger,
    };
    use craft_ui_widgets::display::{Divider, Picture, Shade, Text};
    use craft_ui_widgets::list::{List, ListRow, ThumbAspect};
    use craft_ui_widgets::menu::{Menu, MenuItem};
    use craft_ui_widgets::popover::PopupList;
    use craft_ui_widgets::primitives::IconSpec;
    use craft_ui_widgets::runtime::env::UnitKind;
    use craft_ui_widgets::style::{TypeRole, Variant};
    use craft_ui_widgets::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    use craft_ui_widgets::text::{NumberField, NumberPick, TextField};
    use designcraft_doc::presets::same_name;
    use designcraft_engine::cmd::preflight::{resolved, working_name};

    /// Zoom percentage bounds, matching `canvas::view`'s `0.05..=40.0` clamp.
    const ZOOM_MIN_PERCENT: f64 = 5.0;
    const ZOOM_MAX_PERCENT: f64 = 4000.0;
    /// Zoom presets listed in the status bar's dropdown (percent).
    const ZOOM_PRESETS: &[f64] = &[5.0, 12.5, 25.0, 50.0, 75.0, 100.0, 200.0, 400.0, 800.0, 1600.0];

    /// The document tab strip: a tab per document with its title, the zoom of the view and the unsaved mark, the close
    /// button, and the overflow menu the strip has when the tabs run past its end.
    pub(super) fn doc_tabs(app: &mut DesignApp, ui: &mut egui::Ui) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
        let zoom = app.view().map(|v| v.zoom).unwrap_or(1.0);
        let active = app.session.active_index();
        let docs: Vec<(u64, String, bool)> = app.session.documents().iter().map(|d| (d.uid, d.title(), d.is_dirty())).collect();
        let preview = app.ui.screen_mode == crate::ScreenMode::Preview;
        let tabs: Vec<DocumentTab<u64>> = docs
            .iter()
            .enumerate()
            .map(|(i, (uid, title, dirty))| {
                // The view-mode suffix only in Preview (InDesign shows its GPU mode there).
                let suffix = if Some(i) == active && preview { " [Preview]" } else { "" };
                let label = format!("{} @ {:.0}%{suffix}", crate::rtl::isolate(title), zoom * 100.0);
                DocumentTab::new(*uid, label).modified(*dirty).close_label(format!("{} {title}", tr("Close")))
            })
            .collect();
        let selected = active.and_then(|i| docs.get(i)).map(|d| d.0);
        // The strip's band: the framework's `TabStrip` has no look of its own ("its row is as high as its tabs"), so the
        // host paints it, as main's own code did with the tab-strip colour and a rule along its bottom edge. A `Frame`
        // paints its fill behind what it shows and takes no margin of its own here, so the band is exactly the strip's
        // height and the tabs sit in it rather than below it.
        let t = crate::theme::Tokens::get(ui.ctx());
        let band = egui::Frame::NONE.fill(t.tab_strip).show(ui, |ui| {
            let mut strip = DocumentTabs::new(tr("Documents"), &tabs);
            if let Some(uid) = selected {
                strip = strip.selected(uid);
            }
            strip.show(ui).events
        });
        let events = band.inner;
        // The rule along the band's bottom edge, in the border colour, as main's strip had it.
        ui.painter().line_segment([band.response.rect.left_bottom(), band.response.rect.right_bottom()], egui::Stroke::new(1.0, t.border));
        let index_of = |uid: u64| docs.iter().position(|d| d.0 == uid);
        for event in events {
            match event {
                DocumentTabsEvent::Selected(uid) | DocumentTabsEvent::Picked(uid) => {
                    app.home_over = None;
                    if let Some(i) = index_of(uid) {
                        let _ = app.run("file.activate", json!({"index": i}));
                    }
                }
                DocumentTabsEvent::CloseRequested(uid) => {
                    if let Some(i) = index_of(uid) {
                        crate::menus::close_document(app, Some(i));
                    }
                }
                _ => {}
            }
        }
    }

    /// What a pass of the status bar asks for.
    enum Ask {
        Zoom(f64),
        /// Runs a page step command.
        Step(&'static str),
        /// Goes to what was typed in the page box.
        GoTo(String),
        /// Goes to an entry of the page box's list.
        PageBox(usize),
        PreflightOn(bool),
        PreflightForAll,
        PreflightProfile(panels::preflight::ProfileAsk),
        Preflight,
    }

    /// The entries of the page box's list, keyed by position.
    struct PageNames<'a>(&'a [String]);

    impl DisplayOrder<usize> for PageNames<'_> {
        fn len(&self) -> usize {
            self.0.len()
        }

        fn key(&self, at: usize) -> usize {
            at
        }

        fn index_of(&self, key: &usize) -> Option<usize> {
            (*key < self.0.len()).then_some(*key)
        }

        fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
            self.0.get(at).map(|name| std::borrow::Cow::Borrowed(name.as_str()))
        }
    }

    impl ItemSource<usize> for PageNames<'_> {}

    /// The page box, as InDesign's: a field with the name of the page in view, or of the parent while one is shown
    /// ("A-Parent"), that takes the name of another, and a button with the list of the pages, then the parents.
    fn page_box_shown(ui: &mut egui::Ui, b: &PageBox, view: Option<u64>, (label, list_label): (String, String)) -> Option<Ask> {
        let mut field =
            TextField::new(label, Bind::given(b.current_name().to_owned())).id_salt("status_page").select_on_focus().submits().width_chars(8);
        if let Some(key) = view {
            field = field.edit_target(key);
        }
        let out = field.show(ui);
        // Only Enter and Tab go: a click elsewhere, such as on the canvas, has a place of its own to act on. The name shown
        // goes nowhere: another page can have the same.
        let left = out.submitted || out.left_by_tab.is_some();
        // The next keys are the document's again.
        if out.submitted || out.escaped {
            craft_ui_widgets::runtime::focus::release_keyboard(ui.ctx());
        }
        let typed = out.events.committed().filter(|text| left && !text.trim().is_empty() && text.as_str() != b.current_name()).cloned();
        let button = IconButton::new(IconSpec::svg(crate::icons::id("chevron-down")))
            .id_salt("status_page_list")
            .label(list_label.clone())
            .tooltip(list_label.clone())
            .popup(PopupKind::Listbox)
            .show(ui)
            .response;
        let list = button.id.with("list");
        // The list opens on the press, before the click: scroll to the entry in view in the first pass that shows it.
        let shown_id = list.with("shown");
        let was_shown = ui.data(|data| data.get_temp::<bool>(shown_id)).unwrap_or(false);
        let popup = PopupList::new(list_label.clone(), Bind::kept())
            .overlay(|overlay| overlay.opened_by(&button, Trigger::Click))
            .list(list)
            .show(ui, |ui, _| {
                // The list opens at the entry in view.
                let selection = Selection::new(vec![b.current], Some(b.current), Some(b.current));
                let mut options = List::<usize>::options(list_label.clone()).id(list).selection(Bind::given(selection));
                if !was_shown {
                    options = options.reveal(b.current);
                }
                let shown = options.show_items(ui, &PageNames(&b.names), &mut |at, _| {
                    ListRow::new(b.names.get(*at).cloned().unwrap_or_default()).option().check(*at == b.current)
                });
                shown.events.into_iter().find_map(|event| match event {
                    CollectionEvent::Activate(at) => Some(at),
                    _ => None,
                })
            })
            .inner;
        ui.data_mut(|data| data.insert_temp(shown_id, popup.is_some()));
        let picked = popup.flatten();
        picked.map(Ask::PageBox).or(typed.map(Ask::GoTo))
    }

    /// A page step button beside the page box.
    struct PageButton {
        glyph: &'static str,
        label: &'static str,
        tip: &'static str,
        command: &'static str,
        enabled: bool,
    }

    /// The page step buttons in the order the bar lays them out, two before the page box and two after it. The arrows
    /// point the way the pages lie: with right-to-left binding the next page is on the left. `mirrored`: the interface
    /// runs right to left, so the bar's first button is its rightmost.
    fn page_buttons(app: &DesignApp, mirrored: bool) -> [PageButton; 4] {
        let ends = crate::canvas::step_ends(app);
        let (at_first, at_last) = ends.unwrap_or((true, true));
        let any = ends.is_some();
        let button = |glyph, label, tip, command, enabled| PageButton { glyph, label, tip, command, enabled };
        let previous_tip = if at_first { "First page" } else { "Previous Page" };
        let next_tip = if at_last { "Last page" } else { "Next Page" };
        let first = |glyph| button(glyph, "First Spread", "First Spread", "view.firstPage", any);
        let previous = |glyph| button(glyph, "Previous Page", previous_tip, "view.previousPage", !at_first);
        let next = |glyph| button(glyph, "Next Page", next_tip, "view.nextPage", !at_last);
        let last = |glyph| button(glyph, "Last Spread", "Last Spread", "view.lastPage", any);
        let right_to_left = app.session.active().is_some_and(|d| d.doc.settings.right_to_left_binding);
        // From left to right on the screen.
        let mut buttons = if right_to_left {
            [last("first"), next("prev"), previous("next"), first("last")]
        } else {
            [first("first"), previous("prev"), next("next"), last("last")]
        };
        if mirrored {
            buttons.reverse();
        }
        buttons
    }

    pub(super) fn status_bar(app: &mut DesignApp, ui: &mut egui::Ui) {
        let t = crate::theme::Tokens::get(ui.ctx());
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
        let has_doc = app.session.active().is_some();
        let view_key = app.view_key();
        let zoom = app.view().map(|v| v.zoom).unwrap_or(1.0);
        let buttons = page_buttons(app, ui.ctx().global_style().right_to_left);
        let page_box = crate::canvas::page_box(app);
        let live_preflight = crate::preflight_worker::live(app);
        let for_all = app.session.prefs.preflight.enable_for_all;
        let profile = resolved(&app.session);
        let profile_caption = if profile.unreadable.is_some() {
            tr("{name} (the document's own can't be read) ▾").replace("{name}", &profile.name)
        } else if same_name(&profile.name, &working_name(&app.session)) {
            tr("{name} (working) ▾").replace("{name}", &profile.name)
        } else {
            format!("{} ▾", profile.name)
        };
        let errors = if has_doc { panels::preflight_errors(app, ui.ctx()) } else { None };
        let status =
            app.clipboard_size_status.as_ref().and_then(|status| status.localized(&lang, &app.ui.status)).unwrap_or_else(|| app.ui.status.clone());
        let mut asks: Vec<Ask> = Vec::new();
        let preflight_state = if !live_preflight {
            tr("Off")
        } else {
            match errors {
                // The active document's first check hasn't ended.
                None => tr("Checking"),
                Some(0) => tr("No errors"),
                Some(n) => crate::i18n::count_label(&lang, "errors", n),
            }
        };
        // The bar is as tall as its small controls: a panel given less (the native bar's 17 pt) hides members that don't fit it whole.
        egui::Panel::bottom("status_bar").frame(egui::Frame::NONE).resizable(false).show(ui, |ui| {
            Bar::new(tr("Status"), BarKind::Status).show(ui, |ui, _| {
                if !has_doc {
                    Text::new(status.clone()).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                    return;
                }
                let zoom_label = tr("Zoom");
                let zoom_presets: Vec<Entry<NumberPick>> = ZOOM_PRESETS.iter().map(|&p| Entry::new(NumberPick::Number(p), format!("{p}%"))).collect();
                let mut zoom_field = NumberField::new(zoom_label, Bind::given(Some(zoom * 100.0)))
                    .id_salt("status_zoom")
                    .unit_kind(UnitKind::Percent)
                    .range(ZOOM_MIN_PERCENT..=ZOOM_MAX_PERCENT)
                    .max_decimals(2)
                    .presets(&zoom_presets)
                    .select_on_focus()
                    .sizing(Sizing::Content);
                if let Some(key) = view_key {
                    zoom_field = zoom_field.edit_target(key);
                }
                let zoom_out = zoom_field.show(ui);
                let next_zoom = match (zoom_out.edit.events.committed().copied(), zoom_out.preset) {
                    (Some(Some(v)), _) if v.is_finite() && v > 0.0 => Some(v),
                    (_, Some(NumberPick::Number(v))) if v.is_finite() && v > 0.0 => Some(v),
                    _ => None,
                };
                if let Some(percent) = next_zoom {
                    asks.push(Ask::Zoom((percent / 100.0).clamp(0.05, 40.0)));
                }
                Divider::vertical().show(ui);
                let nav = |ui: &mut egui::Ui, b: &PageButton| {
                    let clicked = IconButton::new(IconSpec::svg(crate::icons::id(b.glyph)))
                        .id_salt(("status_nav", b.glyph))
                        .label(tr(b.label))
                        .tooltip(tr(b.tip))
                        .enabled(b.enabled)
                        .show(ui)
                        .clicked();
                    clicked.then_some(Ask::Step(b.command))
                };
                let [outer_start, start, end, outer_end] = &buttons;
                asks.extend(nav(ui, outer_start));
                asks.extend(nav(ui, start));
                if let Some(b) = &page_box {
                    asks.extend(page_box_shown(ui, b, view_key, (tr("Page"), tr("Pages and parents"))));
                }
                asks.extend(nav(ui, end));
                asks.extend(nav(ui, outer_end));
                Divider::vertical().show(ui);
                asks.extend(panels::preflight::profile_menu(app, ui, &profile, &profile_caption, "status_profile").map(Ask::PreflightProfile));
                // Preflight: overset text is an error.
                Picture::painter("", ThumbAspect::SQUARE, move |cx, rect| {
                    panels::preflight::dot(&cx.painter, &t, rect.center(), errors, live_preflight);
                })
                .id_salt("status_preflight_light")
                .show(ui);
                // As in InDesign, the count opens a menu that leads to the Preflight panel; a double click shows the panel
                // straight away. The button's name starts with the state it paints, so a screen reader gets it too.
                let preflight = tr("Preflight");
                let count = Button::new(format!("{preflight_state}, {preflight}"))
                    .painted(format!("{preflight_state} ▾"))
                    .id_salt("status_preflight")
                    .variant(Variant::GHOST)
                    .show(ui);
                if count.clicks >= 2 {
                    asks.push(Ask::Preflight);
                }
                let _ = Menu::new(preflight).id_salt("status_preflight_menu").opened_by(&count.response, Trigger::Click).show(ui, |ui, _| {
                    if MenuItem::new(tr("Preflight Document")).id_salt("preflight_on").check(live_preflight).show(ui).ran {
                        asks.push(Ask::PreflightOn(!live_preflight));
                    }
                    if MenuItem::new(tr("Enable Preflight for All Documents")).id_salt("preflight_enable").check(for_all).show(ui).ran {
                        asks.push(Ask::PreflightForAll);
                    }
                    Divider::horizontal().show(ui);
                    if MenuItem::new(tr("Define Profiles…")).id_salt("preflight_define").show(ui).ran {
                        asks.push(Ask::PreflightProfile(panels::preflight::ProfileAsk::Define));
                    }
                    if MenuItem::new(tr("Preflight Panel…")).id_salt("preflight_panel").show(ui).ran {
                        asks.push(Ask::Preflight);
                    }
                });
                Text::new(status.clone()).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
            });
        });
        for ask in asks {
            match ask {
                Ask::Zoom(p) => {
                    let _ = app.run("view.zoom", json!({"zoom": p}));
                }
                Ask::Step(command) => {
                    let _ = app.run(command, json!({}));
                }
                Ask::GoTo(text) => {
                    if let Err(e) = crate::canvas::go_to_destination(app, &text) {
                        app.status_announced(e);
                    }
                }
                Ask::PageBox(i) => {
                    if let Some(b) = &page_box {
                        crate::canvas::page_box_go(app, b, i);
                    }
                }
                Ask::PreflightOn(on) => {
                    let _ = app.run("preflight.setOn", json!({"on": on}));
                }
                Ask::PreflightForAll => {
                    let _ = app.run(panels::preflight::FOR_ALL_COMMAND, json!({}));
                }
                Ask::PreflightProfile(ask) => panels::preflight::run_profile_ask(app, ask),
                Ask::Preflight => {
                    // A double click on the count shows the panel at once and leaves no menu open behind it (the first click
                    // opened it; the second would close it, but the click that shows the panel is the one the menu keeps).
                    craft_ui_widgets::runtime::overlay::close_popups(ui.ctx());
                    super::show_preflight(app);
                }
            }
        }
    }
}
