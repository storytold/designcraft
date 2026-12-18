use super::{DesignApp, Tokens, json};

pub fn start_screen(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::start_screen(app, ui);
}

/// Recent files shown on the start screen (File › Open Recent has them all).
const START_SCREEN_RECENT: usize = 8;

/// How often a recent file is looked up on disk again, in ms: the start screen and the Open Recent
/// menu draw every frame and must not touch the file system each time.
pub(super) const RECENT_STAT_MS: f64 = 3000.0;

/// A recent file as last seen on disk.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RecentStat {
    pub exists: bool,
    pub modified: Option<std::time::SystemTime>,
    checked: f64,
}

/// Whether recent file `path` is there and when it last changed, looked up again at most every
/// [`RECENT_STAT_MS`].
pub(crate) fn recent_file_stat(ctx: &egui::Context, path: &str) -> RecentStat {
    recent_file_stat_at(ctx, path, crate::now_ms())
}

pub(super) fn recent_file_stat_at(ctx: &egui::Context, path: &str, now: f64) -> RecentStat {
    let key = egui::Id::unique(("recent_stat", path));
    if let Some(st) = ctx.data(|d| d.get_temp::<RecentStat>(key))
        && (0.0..RECENT_STAT_MS).contains(&(now - st.checked))
    {
        return st;
    }
    let meta = designcraft_engine::io::metadata(path).ok().filter(designcraft_engine::io::Metadata::is_file);
    let st = RecentStat { exists: meta.is_some(), modified: meta.and_then(|m| m.modified().ok()), checked: now };
    ctx.data_mut(|d| d.insert_temp(key, st.clone()));
    st
}

/// The texture of a recent file's saved first-page picture, decoded once per file version.
fn recent_preview_texture(ctx: &egui::Context, path: &str, modified: Option<std::time::SystemTime>) -> Option<egui::TextureHandle> {
    type Cached = (Option<std::time::SystemTime>, Option<egui::TextureHandle>);
    let key = egui::Id::unique(("recent_preview", path));
    if let Some((m, tex)) = ctx.data(|d| d.get_temp::<Cached>(key))
        && m == modified
    {
        return tex;
    }
    let tex = designcraft_engine::cmd::recent_preview(path).and_then(|p| {
        let size = [usize::try_from(p.width).ok()?, usize::try_from(p.height).ok()?];
        (size[0].checked_mul(size[1])?.checked_mul(4)? == p.rgba.len()).then(|| {
            ctx.load_texture(format!("recent_preview:{path}"), egui::ColorImage::from_rgba_unmultiplied(size, &p.rgba), egui::TextureOptions::LINEAR)
        })
    });
    ctx.data_mut(|d| d.insert_temp::<Cached>(key, (modified, tex.clone())));
    tex
}

/// The start screen on the framework's components: the welcome text and the three buttons, the community card, the recent
/// files and the presets as cards, with the same commands.
mod framework {
    use super::{DesignApp, START_SCREEN_RECENT, Tokens, json, recent_file_stat, recent_preview_texture};
    use crate::file_providers::{Host, RecentChoice};
    use craft_behavior::{Metrics, NavShape, Roving, Sense};
    use craft_ui_panels::sections::GroupBox;
    use craft_ui_widgets::buttons::{Button, Link};
    use craft_ui_widgets::contract::{
        BodyLayout, Common, Component, Container, ContainerProps, Cx, MeasureCx, PaintUi, Pointer as _, Props as _, Role, Scroll, Show as _,
        ShowContainer as _, Sizing, clicked,
    };
    use craft_ui_widgets::display::{Picture, PictureSize, Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::list::{ThumbAspect, ThumbSize};
    use craft_ui_widgets::runtime::env::Label;
    use craft_ui_widgets::style::{ComponentStyle, FocusLook, StyleCx, TypeRole, Variant};

    #[derive(Clone, Debug, PartialEq)]
    struct TileStyle(Option<FocusLook>);

    impl ComponentStyle for TileStyle {
        fn focus(&self) -> Option<&FocusLook> {
            self.0.as_ref()
        }

        fn metrics(&self) -> Metrics {
            Metrics::new()
        }
    }

    /// A plain wrapping row, like `Row`, with one Tab stop and arrow navigation in tile order.
    #[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
    #[component(container, unregistered)]
    struct TileRow {
        #[common]
        common: Common,
        #[container]
        props: ContainerProps,
    }

    impl TileRow {
        fn new() -> Self {
            Self { common: Common::new(), props: ContainerProps::new().layout(BodyLayout::row().wrap(true)).roving(Roving::new(NavShape::Flat)) }
        }
    }

    impl Component for TileRow {
        const ROLE: Role = Role::None;
        type Style = TileStyle;
        type Output = egui::Response;

        fn style(_: &StyleCx<'_>, _: TileRowStyleKey) -> TileStyle {
            TileStyle(None)
        }

        fn sense(&self) -> Sense {
            Sense::empty()
        }

        fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
            cx.response.clone()
        }
    }

    impl Container for TileRow {}

    /// The framework owns the button's hit target, name, real focus and activation. The app paints the flat face.
    #[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
    #[component(content_painter, unregistered)]
    struct Tile<'a> {
        #[common]
        common: Common,
        face: &'a dyn Fn(&egui::Painter, egui::Rect),
    }

    impl<'a> Tile<'a> {
        fn new(label: impl Into<Label>, face: &'a dyn Fn(&egui::Painter, egui::Rect)) -> Self {
            Self { common: Common::new(), face }.label(label)
        }
    }

    impl Component for Tile<'_> {
        const ROLE: Role = Role::BUTTON;
        const PARTS: bool = false;
        type Style = TileStyle;
        type Output = egui::Response;

        fn style(cx: &StyleCx<'_>, _: TileStyleKey) -> TileStyle {
            TileStyle(Some(cx.focus_look()))
        }

        fn measure(&mut self, _: &MeasureCx<'_, Self>) -> egui::Vec2 {
            egui::vec2(120.0, 150.0)
        }

        fn sense(&self) -> Sense {
            Sense::CLICK | Sense::FOCUS
        }

        fn update(&mut self, cx: &mut Cx<'_, Self>) {
            cx.join_roving();
        }

        fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
            let content = ui.content_painter(cx);
            let t = Tokens::get(content.painter.ctx());
            content.painter.rect_filled(cx.rect, 6.0, if cx.hit() { t.hover } else { t.panel });
            (self.face)(&content.painter, cx.rect);
        }

        fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
            cx.response.clone()
        }
    }

    /// What a click on the screen asks for.
    enum Ask {
        Run(&'static str, serde_json::Value),
        Recent(usize),
        Preset(&'static str),
    }

    /// A button label from a key that the catalogue spells with padding spaces.
    fn padded(lang: &str, key: &str) -> String {
        crate::i18n::tr(lang, key).trim().to_owned()
    }

    pub(super) fn provider_recents(host: &Host, lang: &str, ui: &mut egui::Ui) -> Option<RecentChoice> {
        let group = host.recent_group(lang)?;
        let tokens = Tokens::get(ui.ctx());
        Text::new(group.heading).role(TypeRole::BodyStrong).sizing(Sizing::FillWidth).show(ui);
        let mut choice = None;
        if group.resources.is_empty() {
            Text::new(crate::i18n::tr(lang, "No recent files from this provider")).shade(Shade::Muted).show(ui);
        } else {
            Stack::new().id_salt(("start_provider_scroll", &group.connection_id)).fill_width().scroll(Scroll::vertical()).room_height(180.0).show(
                ui,
                |ui, _| {
                    TileRow::new().id_salt(("start_provider_rows", &group.connection_id)).show(ui, |ui, _| {
                        for resource in &group.resources {
                            let name = &resource.name;
                            let face = |painter: &egui::Painter, rect: egui::Rect| {
                                let label =
                                    crate::rtl::truncated(painter.ctx(), name, crate::theme::semibold(12.0), tokens.text_strong, rect.width() - 12.0);
                                painter.galley(rect.center() - label.size() * 0.5, label, tokens.text_strong);
                            };
                            let tile = Tile::new(name.clone(), &face).id_salt(&resource.id).tooltip(resource.updated_at.clone()).show(ui);
                            if clicked(&tile) {
                                choice = Some(RecentChoice { connection_id: group.connection_id.clone(), resource_id: resource.id.clone() });
                            }
                        }
                    });
                },
            );
        }
        choice
    }

    pub(super) fn start_screen(app: &mut DesignApp, ui: &mut egui::Ui) {
        let t = Tokens::get(ui.ctx());
        let r = ui.available_rect_before_wrap();
        ui.painter().rect_filled(r, 0.0, t.panel_darker);
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
        let rows: Vec<(usize, String)> = app.session.prefs.recent_files.iter().take(START_SCREEN_RECENT).cloned().enumerate().collect();
        let mut asks: Vec<Ask> = Vec::new();
        let ctx = ui.ctx().clone();
        let room = (r.height() - 96.0).max(120.0);
        ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink(48.0)), |ui| {
            Stack::new().id_salt("start_screen").fill_width().scroll(Scroll::vertical()).room_height(room).show(ui, |ui, _| {
                Text::new(tr("Welcome to DesignCraft")).role(TypeRole::Title).sizing(Sizing::FillWidth).show(ui);
                Text::new(tr("Page layout for print and screen — fast, open and scriptable.")).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                Row::new().id_salt("start_actions").wrap(true).show(ui, |ui, _| {
                    if Button::new(padded(&lang, "  New file  ")).id_salt("start_new").variant(Variant::PRIMARY).show(ui).clicked() {
                        asks.push(Ask::Run("app.newDocumentDialog", json!({})));
                    }
                    if Button::new(padded(&lang, "  Open  ")).id_salt("start_open").show(ui).clicked() {
                        asks.push(Ask::Run("app.openDialog", json!({})));
                    }
                    if Button::new(padded(&lang, "  Open sample magazine  ")).id_salt("start_sample").show(ui).clicked() {
                        asks.push(Ask::Run("file.newSample", json!({})));
                    }
                });
                GroupBox::new(tr("Join the ArtCraft community"), None).id_salt("start_community").show(ui, |ui, _| {
                    Row::new().id_salt("start_community_row").fill_width().show(ui, |ui, _| {
                        Picture::painter("", ThumbAspect::SQUARE, move |cx, rect| {
                            crate::about::paint_mark_in(cx.painter.ctx(), &cx.painter, rect, crate::about::BRAND);
                        })
                        .id_salt("start_mark")
                        .extent(PictureSize::Thumb(ThumbSize::Large))
                        .show(ui);
                        Stack::new().id_salt("start_community_text").fill_width().show(ui, |ui, _| {
                            Text::new(tr("Get help, share your layouts and shape what we build next."))
                                .shade(Shade::Muted)
                                .sizing(Sizing::FillWidth)
                                .show(ui);
                            Row::new().id_salt("start_links").wrap(true).show(ui, |ui, _| {
                                for (text, id) in
                                    [("DesignCraft page", "help.appPage"), ("GitHub", "help.github"), ("getartcraft.com", "help.website")]
                                {
                                    let url = designcraft_engine::links::get(&id[5..]).unwrap_or_default();
                                    if Link::new(text).url(url.to_string()).id_salt(id).show(ui).clicked() {
                                        asks.push(Ask::Run(id, json!({})));
                                    }
                                }
                            });
                        });
                        if crate::about::discord_framework(ui, tr("Join our Discord"), "start_discord") {
                            asks.push(Ask::Run("help.discord", json!({})));
                        }
                    });
                });
                let provider_shown = app.file_providers.recent_group(&lang).is_some();
                if let Some(choice) = provider_recents(&app.file_providers, &lang, ui) {
                    asks.push(Ask::Run("file.openProviderResource", json!({"connectionId": choice.connection_id, "resourceId": choice.resource_id})));
                }
                if !rows.is_empty() {
                    // Under a provider's group the device list needs a name of its own.
                    let heading = if provider_shown { "Recent files on this device" } else { "Recent files" };
                    Text::new(tr(heading)).role(TypeRole::BodyStrong).sizing(Sizing::FillWidth).show(ui);
                    TileRow::new().id_salt("start_recent").show(ui, |ui, _| {
                        for (i, path) in &rows {
                            let stat = recent_file_stat(&ctx, path);
                            let modified = stat.exists.then_some(stat.modified).flatten();
                            let tex = modified.and_then(|m| recent_preview_texture(&ctx, path, Some(m)));
                            let there = stat.exists;
                            // The name without `.designcraft`.
                            let label = crate::menus::recent_label(path);
                            let name = label.strip_suffix(".designcraft").unwrap_or(&label).to_string();
                            let face = |painter: &egui::Painter, cr: egui::Rect| {
                                let page = egui::Rect::from_center_size(cr.center() - egui::vec2(0.0, 14.0), egui::vec2(80.0, 100.0));
                                if let Some(tex) = &tex {
                                    let size = tex.size_vec2();
                                    let k = (page.width() / size.x).min(page.height() / size.y);
                                    let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                                    painter.image(tex.id(), egui::Rect::from_center_size(page.center(), size * k), uv, egui::Color32::WHITE);
                                } else {
                                    let blank = egui::Color32::from_gray(if there { 245 } else { 110 });
                                    painter.rect_filled(page, 0.0, blank);
                                }
                                // The name is cut to the tile's width: it must not run into its neighbour.
                                let galley =
                                    crate::rtl::truncated(painter.ctx(), &name, crate::theme::semibold(11.0), t.text_strong, cr.width() - 12.0);
                                painter.galley(egui::pos2(cr.center().x - galley.size().x / 2.0, cr.max.y - 18.0), galley, t.text_strong);
                            };
                            let resp = Tile::new(name.clone(), &face).id_salt(path).tooltip(path.clone()).show(ui);
                            if clicked(&resp) {
                                asks.push(Ask::Recent(*i));
                            }
                        }
                    });
                }
                Text::new(tr("Start a new document")).role(TypeRole::BodyStrong).sizing(Sizing::FillWidth).show(ui);
                TileRow::new().id_salt("start_presets").show(ui, |ui, _| {
                    // A page tile: the panel colour behind a white page, the preset's name and size under it, and no
                    // control chrome (as main draws them).
                    for p in designcraft_doc::build::PRESETS.iter().filter(|p| p.intent == designcraft_doc::Intent::Print) {
                        let face = |painter: &egui::Painter, cr: egui::Rect| {
                            let k = (80.0 / p.width.max(p.height)) as f32;
                            let page = egui::Rect::from_center_size(
                                cr.center() - egui::vec2(0.0, 14.0),
                                egui::vec2(p.width as f32 * k, p.height as f32 * k),
                            );
                            painter.rect_filled(page, 0.0, egui::Color32::from_gray(245));
                            painter.text(
                                egui::pos2(cr.center().x, cr.max.y - 26.0),
                                egui::Align2::CENTER_CENTER,
                                p.name,
                                crate::theme::semibold(12.0),
                                t.text_strong,
                            );
                            let size = format!(
                                "{} × {}",
                                designcraft_geom::format_measure(p.width, p.units),
                                designcraft_geom::format_measure(p.height, p.units)
                            );
                            painter.text(
                                egui::pos2(cr.center().x, cr.max.y - 11.0),
                                egui::Align2::CENTER_CENTER,
                                size,
                                egui::FontId::proportional(10.0),
                                t.text_dim,
                            );
                        };
                        if clicked(&Tile::new(p.name, &face).id_salt(p.name).show(ui)) {
                            asks.push(Ask::Preset(p.name));
                        }
                    }
                });
            });
        });
        for ask in asks {
            match ask {
                Ask::Run(id, params) => {
                    let _ = app.run(id, params);
                }
                Ask::Recent(i) => {
                    let _ = app.run("app.openRecent", json!({"index": i}));
                }
                Ask::Preset(name) => {
                    let _ = app.run("file.new", json!({"preset": name}));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers};
    use egui_kittest::kittest::{NodeT as _, Queryable as _};

    #[test]
    fn start_screen_tiles_are_reachable_and_activatable_from_the_keyboard() {
        for activate in [Key::Space, Key::Enter] {
            let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            for file in ["last-recent", "missing-preview", "first-recent"] {
                app.session.prefs.note_recent_file(&format!("/nonexistent/designcraft-start-test/{file}.designcraft"));
            }
            let ctx = crate::test_window::context();
            crate::theme::install_fonts(&ctx, "");
            app.install_framework(&ctx);
            app.raw_input_hook(&ctx, &mut egui::RawInput::default());
            let mut h = egui_kittest::Harness::builder().with_context(ctx.clone()).with_size(egui::vec2(1440.0, 950.0)).build_ui_state(
                |ui, app: &mut DesignApp| {
                    app.logic(&ui.ctx().clone());
                    app.ui(ui);
                },
                app,
            );
            let step = |h: &mut egui_kittest::Harness<'_, DesignApp>, event: Option<Event>| {
                let mut raw = std::mem::take(h.input_mut());
                raw.events.extend(event);
                h.state_mut().raw_input_hook(&ctx, &mut raw);
                *h.input_mut() = raw;
                h.step();
            };
            let key = |h: &mut egui_kittest::Harness<'_, DesignApp>, key| {
                for pressed in [true, false] {
                    step(h, Some(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }));
                }
                step(h, None);
            };
            for _ in 0..3 {
                step(&mut h, None);
            }
            let focused = |h: &egui_kittest::Harness<'_, DesignApp>, label| {
                h.query_by_role_and_label(egui::accesskit::Role::Button, label).is_some_and(|n| n.accesskit_node().is_focused())
            };
            let mut visited = Vec::new();
            for _ in 0..80 {
                if focused(&h, "first-recent") {
                    break;
                }
                let root = h.queryable_node();
                let names: Vec<_> = root
                    .children_recursive()
                    .filter(|node| node.accesskit_node().is_focused())
                    .filter_map(|node| node.accesskit_node().label().as_deref().map(str::to_owned))
                    .collect();
                visited.push(names);
                key(&mut h, Key::Tab);
            }
            assert!(focused(&h, "first-recent"), "Tab enters the recent tiles on the first file; visited {visited:?}");

            if activate == Key::Space {
                key(&mut h, Key::ArrowRight);
                assert!(focused(&h, "missing-preview"), "Right focuses the next recent file");
                key(&mut h, activate);
                let dialog = h.state().ui.dialog.as_ref().expect("Space opens the recent-file error");
                assert_eq!(dialog.fields["file"], "missing-preview.designcraft");
            } else {
                key(&mut h, Key::Tab);
                assert!(focused(&h, "Letter"), "Tab leaves the recent group and enters the presets");
                key(&mut h, Key::End);
                assert!(focused(&h, "Postcard"), "End focuses the last preset");
                // The Japanese print presets sit between B5 and Business Card, as the New Document
                // list has them.
                for label in [
                    "Business Card",
                    "Japanese Business Card (91 × 55 mm)",
                    "B6 (JIS 128 × 182 mm)",
                    "Japanese Double Postcard (148 × 200 mm)",
                    "Japanese Postcard (100 × 148 mm)",
                    "AB (210 × 257 mm)",
                    "Kiku (152 × 227 mm)",
                    "Shiroku (127 × 188 mm)",
                    "Shinsho (103 × 182 mm)",
                    "Bunko (105 × 148 mm)",
                    "B5",
                    "A6",
                ] {
                    key(&mut h, Key::ArrowLeft);
                    assert!(focused(&h, label), "Left focuses the adjacent preset, {label}");
                }
                key(&mut h, activate);
                let doc = &h.state().session.active().expect("Enter opens a preset document").doc;
                let p = designcraft_doc::build::PRESETS.iter().find(|p| p.name == "A6").unwrap();
                assert!((doc.settings.page_width - p.width).abs() < 0.01, "Enter opens the named preset");
            }
        }
    }

    #[test]
    fn start_screen_provider_recents_keep_the_next_section_in_reach_and_scroll_to_the_last_project() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let ctx = crate::test_window::context();
        crate::theme::install_fonts(&ctx, "");
        app.install_framework(&ctx);
        let host = app.file_providers.clone();
        host.set_session("0123456789abcdef0123456789abcdef".into()).unwrap();
        let connection = host.connect("test".into(), "Test storage".into(), "account".into()).unwrap();
        host.set_resources(
            &connection,
            (0..100)
                .map(|index| crate::file_providers::Resource {
                    id: format!("project-{index}"),
                    name: format!("Project {index:02}.designcraft"),
                    updated_at: String::new(),
                })
                .collect(),
        )
        .unwrap();
        let mut h = egui_kittest::Harness::builder().with_context(ctx).with_size(egui::vec2(500.0, 360.0)).build_ui_state(
            move |ui, choice: &mut Option<crate::file_providers::RecentChoice>| {
                if let Some(clicked) = framework::provider_recents(&host, "", ui) {
                    *choice = Some(clicked);
                }
                ui.label("Document presets");
            },
            None,
        );
        h.run_steps(3);
        let first = h.get_by_label("Project 00.designcraft").rect();
        let presets = h.get_by_label("Document presets").rect();
        assert!(presets.bottom() < 360.0);
        assert!(h.query_by_label("Recent files on this device").is_none(), "provider_recents leaves the device heading to its caller");
        h.event(egui::Event::PointerMoved(first.center()));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -12000.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        });
        h.run_steps(20);
        let last = h.get_by_label("Project 99.designcraft");
        assert!(last.rect().bottom() < presets.top());
        last.click();
        h.run_steps(2);
        let choice = h.state().as_ref().unwrap();
        assert_eq!((choice.connection_id.as_str(), choice.resource_id.as_str()), (connection.as_str(), "project-99"));
    }
}
