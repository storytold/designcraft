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

/// Keep command feedback before pending print feedback so an unrelated error stays readable.
fn status_text(app: &DesignApp) -> String {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(print) = &app.pending_print {
        let tr = |s| crate::i18n::tr(&app.ui.language, s);
        let printing = tr("Printing…");
        let label = if app.close_requested_pending { tr("Waiting for printing to finish before closing…") } else { printing };
        let pending = format!("{label} {}", print.title);
        if !app.ui.status.is_empty() && app.ui.status != printing {
            return format!("{} · {pending}", app.ui.status);
        }
        return pending;
    }
    app.ui.status.clone()
}

pub fn status_bar(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::status_bar(app, ui);
}

/// The document tabs and the status bar on the framework's components: the same commands, the same page box and
/// Preflight menu, and the same refusal to run anything for a click that a longer press turns into something else.
mod framework {
    use super::{DesignApp, json, panels};
    use crate::panels::tabs::TabGlyph;
    use craft_ui_widgets::bars::{Bar, BarKind};
    use craft_ui_widgets::buttons::{Button, IconButton};
    use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing, Trigger};
    use craft_ui_widgets::display::{Divider, Picture, Shade, Text};
    use craft_ui_widgets::list::ThumbAspect;
    use craft_ui_widgets::menu::{Menu, MenuItem};
    use craft_ui_widgets::pickers::Select;
    use craft_ui_widgets::primitives::IconSpec;
    use craft_ui_widgets::style::{TypeRole, Variant};
    use craft_ui_widgets::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};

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
        Page(usize),
        PageBox(usize),
        Preflight,
    }

    pub(super) fn status_bar(app: &mut DesignApp, ui: &mut egui::Ui) {
        let t = crate::theme::Tokens::get(ui.ctx());
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
        let has_doc = app.session.active().is_some();
        let zoom = app.view().map(|v| v.zoom).unwrap_or(1.0);
        let pages = app.session.active().map(|d| d.doc.page_count()).unwrap_or(1);
        let cur = crate::canvas::current_page(app).unwrap_or(0);
        let page_box = crate::canvas::page_box(app);
        let errors = if has_doc { panels::preflight_errors(app, ui.ctx()) } else { None };
        let status = super::status_text(app);
        let mut asks: Vec<Ask> = Vec::new();
        let preflight_count = match errors {
            // The active document's first check hasn't ended.
            None => format!("{} ▾", tr("Checking")),
            Some(0) => format!("{} ▾", tr("No errors")),
            Some(n) => {
                format!("{} ▾", crate::i18n::count_label(&lang, if n == 1 && !crate::i18n::category_first(&lang) { "error" } else { "errors" }, n))
            }
        };
        let dot = match errors {
            None => t.text_dim,
            Some(0) => egui::Color32::from_rgb(60, 200, 90),
            Some(_) => egui::Color32::from_rgb(235, 50, 50),
        };
        // The bar is as tall as its small controls: a panel given less (the native bar's 17 pt) hides members that don't fit it whole.
        egui::Panel::bottom("status_bar").frame(egui::Frame::NONE).resizable(false).show(ui, |ui| {
            Bar::new(tr("Status"), BarKind::Status).show(ui, |ui, _| {
                if !has_doc {
                    Text::new(status.clone()).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                    return;
                }
                let zoom_label = tr("Zoom");
                let opener = Button::new(zoom_label.clone())
                    .painted(format!("{:.2}% ▾", zoom * 100.0))
                    .id_salt("status_zoom")
                    .variant(Variant::GHOST)
                    .show(ui);
                let _ = Menu::new(zoom_label).id_salt("status_zoom_menu").opened_by(&opener.response, Trigger::Click).show(ui, |ui, _| {
                    for p in [0.05, 0.125, 0.25, 0.5, 0.75, 1.0, 2.0, 4.0, 8.0, 16.0] {
                        if MenuItem::new(format!("{}%", p * 100.0)).id_salt(format!("zoom_{p}")).show(ui).ran {
                            asks.push(Ask::Zoom(p));
                        }
                    }
                });
                Divider::vertical().show(ui);
                let nav = |ui: &mut egui::Ui, glyph: &'static str, label: &str| {
                    let face = TabGlyph(glyph);
                    IconButton::new(IconSpec::glyph(&face))
                        .id_salt(("status_nav", glyph))
                        .label(label.to_owned())
                        .tooltip(label.to_owned())
                        .show(ui)
                        .clicked()
                };
                if nav(ui, "first", &tr("First Spread")) {
                    asks.push(Ask::Page(0));
                }
                if nav(ui, "prev", &tr("Previous Spread")) {
                    asks.push(Ask::Page(cur.saturating_sub(1)));
                }
                // The page box, as InDesign's: the page in view, or the parent while one is shown ("A-Parent"); its list
                // holds the pages, then the parents. It is a select, so its accessible value is the name shown.
                if let Some(b) = &page_box {
                    let entries: Vec<Entry<usize>> = b.names.iter().enumerate().map(|(i, nm)| Entry::new(i, nm.clone())).collect();
                    let picked =
                        Select::new(tr("Page"), Bind::given(b.current), &entries).id_salt("status_page").show(ui).events.committed().copied();
                    if let Some(i) = picked {
                        asks.push(Ask::PageBox(i));
                    }
                }
                if nav(ui, "next", &tr("Next Spread")) {
                    asks.push(Ask::Page((cur + 1).min(pages.saturating_sub(1))));
                }
                if nav(ui, "last", &tr("Last Spread")) {
                    asks.push(Ask::Page(pages.saturating_sub(1)));
                }
                Divider::vertical().show(ui);
                Text::new(tr("[Basic] (working) ▾")).role(TypeRole::Caption).show(ui);
                // Preflight: overset text is an error.
                Picture::painter("", ThumbAspect::SQUARE, move |cx, rect| {
                    cx.painter.circle_filled(rect.center(), 4.0, dot);
                })
                .id_salt("status_preflight_light")
                .show(ui);
                // As in InDesign, the count opens a menu that leads to the Preflight panel; a double click shows the panel
                // straight away.
                let count_label = tr("Preflight");
                let count =
                    Button::new(count_label.clone()).painted(preflight_count.clone()).id_salt("status_preflight").variant(Variant::GHOST).show(ui);
                if count.clicks >= 2 {
                    asks.push(Ask::Preflight);
                }
                let _ = Menu::new(count_label).id_salt("status_preflight_menu").opened_by(&count.response, Trigger::Click).show(ui, |ui, _| {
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
                Ask::Page(i) => crate::canvas::go_to_page(app, i),
                Ask::PageBox(i) => {
                    if let Some(b) = &page_box {
                        crate::canvas::page_box_go(app, b, i);
                    }
                }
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    /// A pending driver must not conceal a later Save error, including while Quit is deferred.
    #[test]
    fn pending_print_keeps_other_command_errors_visible() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"title":"Printed snapshot"})).unwrap();
        let (release, wait) = std::sync::mpsc::channel();
        app.test_print = Some(Box::new(move |_, _, _| {
            wait.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
            Ok(json!({"pages":1}))
        }));
        // An explicit nonexistent queue prevents fallback to a physical default printer.
        app.run("file.print", json!({"printer":"DesignCraft synthetic regression queue (nonexistent)"})).unwrap();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1000.0, 100.0)).build_ui_state(
            |ui, app| {
                let id = egui::Id::unique("pending_print_status_fonts");
                if ui.data(|d| d.get_temp::<bool>(id)).is_none() {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    ui.data_mut(|d| d.insert_temp(id, true));
                    return;
                }
                status_bar(app, ui);
            },
            app,
        );
        h.run_steps(2);
        assert!(h.query_by_label("Printing… Printed snapshot").is_some());
        h.state_mut().status_error("Save", "synthetic disk full");
        h.run_steps(2);
        assert!(h.query_by_label("Save: synthetic disk full · Printing… Printed snapshot").is_some());
        h.state_mut().close_requested_pending = true;
        h.run_steps(2);
        assert!(h.query_by_label("Save: synthetic disk full · Waiting for printing to finish before closing… Printed snapshot").is_some());
        let app = h.state_mut();
        app.ui.dialog = Some(crate::dialogs::Dialog::new("test", json!({})));
        crate::dialogs::open_print(app);
        assert_eq!(app.ui.dialog.as_ref().unwrap().id, "test", "a second Print dialog must not start printer discovery");
        h.run_steps(2);
        assert!(
            h.query_by_label("Print: Another print job is still running. · Waiting for printing to finish before closing… Printed snapshot")
                .is_some()
        );
        release.send(()).unwrap();
    }
}
