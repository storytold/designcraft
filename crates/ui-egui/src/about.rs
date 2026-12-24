//! Help › About DesignCraft: tabs About · Contributors · Models. About is the splash with the
//! ArtCraft mark, version, and community links (Discord first and largest), plus the other ArtCraft
//! apps; Contributors and Models are the compiled-in credits (`crate::credits`).

use designcraft_engine::links;
use egui::{Color32, Rect, Stroke, pos2, vec2};
use serde_json::json;

use crate::DesignApp;

/// ArtCraft brand blue (from `docs/brand/artcraft-mark.svg`).
pub const BRAND: Color32 = Color32::from_rgb(0x4e, 0x7b, 0xfb);
/// Discord's brand colour, used for the "Join our Discord" buttons (colour only; no Discord artwork).
pub const DISCORD: Color32 = Color32::from_rgb(0x58, 0x65, 0xf2);

/// The ArtCraft mark outline (viewBox -10 -19.42 136.34 136.34), from `docs/brand/artcraft-mark.svg`.
const MARK_PATH: &str = "M104.28,49.49L81.55,0h-31.23l-3.17,4.76L14.75,53.63,0,75.85l21.55,21.55,63.79-36.94,16.99,37.04,14.01-21.74-12.06-26.27ZM32.89,65.66l32.42-48.87,10.91,23.77-43.32,25.09Z";

/// The other ArtCraft apps (app-page slug, name, what it is) — same list as the README.
pub const SIBLINGS: &[(&str, &str, &str)] = &[
    ("photocraft", "PhotoCraft", "image editing"),
    ("vectorcraft", "VectorCraft", "vector illustration"),
    ("filmcraft", "FilmCraft", "video editing, color and sound"),
    ("lightcraft", "LightCraft", "photo library and raw development"),
    ("pdfcraft", "PdfCraft", "reading, organizing and protecting PDFs"),
    ("effectcraft", "EffectCraft", "motion graphics and visual effects"),
];

/// The About window's tabs, in `UiState::about_tab` order (`help.about {tab}` names them in lowercase).
pub const ABOUT_TABS: [&str; 3] = ["About", "Contributors", "Models"];

/// Paint the ArtCraft mark into `rect` (square), rasterised once per size and cached, on a painter that is not a `Ui`'s (a framework picture's).
pub fn paint_mark_in(ctx: &egui::Context, painter: &egui::Painter, rect: Rect, color: Color32) {
    use designcraft_render::vello_cpu::{self, kurbo, peniko};
    let ppp = ctx.pixels_per_point();
    let px = ((rect.width().min(rect.height()) * ppp).round() as u32).clamp(8, 1024);
    let key = egui::Id::unique(("artcraft_mark", px, color.to_array()));
    let tex: Option<egui::TextureHandle> = ctx.data(|d| d.get_temp(key));
    let tex = tex.unwrap_or_else(|| {
        let mut rc = vello_cpu::RenderContext::new_with(px as u16, px as u16, vello_cpu::RenderSettings { num_threads: 0, ..Default::default() });
        let k = px as f64 / 136.34;
        rc.set_transform(kurbo::Affine::scale(k) * kurbo::Affine::translate((10.0, 19.42)));
        let [r, g, b, a] = color.to_srgba_unmultiplied();
        rc.set_paint(peniko::Color::from_rgba8(r, g, b, a));
        if let Ok(p) = kurbo::BezPath::from_svg(MARK_PATH) {
            rc.fill_path(&p);
        }
        rc.flush();
        let mut pm = vello_cpu::Pixmap::new(px as u16, px as u16);
        let mut res = vello_cpu::Resources::new();
        rc.render(&mut pm, &mut res);
        let ci = egui::ColorImage::from_rgba_premultiplied([px as usize, px as usize], pm.data_as_u8_slice());
        let t = crate::widgets::load_texture(ctx, "artcraft_mark", ci, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(key, t.clone()));
        t
    });
    let side = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), vec2(side, side));
    painter.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

/// A speech-bubble glyph (drawn in code) for Discord buttons.
pub fn paint_chat_icon(p: &egui::Painter, c: egui::Pos2, s: f32, color: Color32) {
    let body = Rect::from_center_size(c - vec2(0.0, s * 0.06), vec2(s, s * 0.72));
    p.rect_filled(body, s * 0.24, color);
    let tail = vec![
        pos2(body.left() + s * 0.22, body.bottom() - 1.0),
        pos2(body.left() + s * 0.12, body.bottom() + s * 0.24),
        pos2(body.left() + s * 0.44, body.bottom() - 1.0),
    ];
    p.add(egui::Shape::convex_polygon(tail, color, Stroke::NONE));
    let eye = s * 0.09;
    let bg = if color.r() as u32 + color.g() as u32 + color.b() as u32 > 380 { DISCORD } else { Color32::WHITE };
    p.circle_filled(body.center() - vec2(s * 0.18, 0.0), eye, bg);
    p.circle_filled(body.center() + vec2(s * 0.18, 0.0), eye, bg);
}

pub fn show(app: &mut DesignApp, ctx: &egui::Context) {
    if !app.ui.about {
        return;
    }
    framework::show(app, ctx);
}

/// Help › About on the framework: a dialog with its three tabs, the same links, commands and credits.
mod framework {
    use super::{ABOUT_TABS, BRAND, DesignApp, SIBLINGS, json, links, paint_chat_icon, paint_mark_in};
    use craft_ui_panels::dialog::Dialog as FrameworkDialog;
    use craft_ui_panels::sections::{DialogRole, FooterButton};
    use craft_ui_widgets::buttons::{Button, Link};
    use craft_ui_widgets::choice::Segmented;
    use craft_ui_widgets::contract::{Bind, Entry, LeastWidth, Politeness, Props as _, Show as _, ShowContainer as _, Sizing, announce};
    use craft_ui_widgets::display::{Divider, Picture, PictureSize, Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::list::{ThumbAspect, ThumbSize};
    use craft_ui_widgets::primitives::{IconSpec, Span};
    use craft_ui_widgets::runtime::overlay::Backdrop;
    use craft_ui_widgets::style::{TypeRole, Variant};
    use craft_ui_widgets::text::SelectableText;

    /// The speech bubble of the Discord buttons.
    #[derive(craft_ui::contract::MemoProps)]
    struct Chat;

    impl craft_ui_widgets::primitives::Glyph for Chat {
        fn paint(
            &self,
            painter: &egui::Painter,
            _tokens: &craft_ui_widgets::style::UiTokens,
            rect: egui::Rect,
            color: egui::Color32,
            _mirrored: bool,
        ) {
            paint_chat_icon(painter, rect.center(), rect.width().min(rect.height()), color);
        }
    }

    /// The Join our Discord button: the accent button with the speech bubble before its label; whether it was clicked.
    pub fn discord_button(ui: &mut egui::Ui, label: String, salt: &str) -> bool {
        let face = Chat;
        Button::new(label)
            .id_salt(salt.to_owned())
            .variant(Variant::PRIMARY)
            .icon(IconSpec::glyph(&face))
            .tooltip(links::DISCORD.to_owned())
            .show(ui)
            .clicked()
    }

    pub(super) fn show(app: &mut DesignApp, ctx: &egui::Context) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
        let mut opened = true;
        let mut open: Option<&'static str> = None;
        let mut urls: Vec<String> = Vec::new();
        let tab = app.ui.about_tab;
        let mut next_tab = tab;
        let own = crate::dialogs::framework::own_windows(app);
        let shown = egui::Area::new(egui::Id::unique("about_framework_host")).order(egui::Order::Foreground).show(ctx, |ui| {
            let dialog = FrameworkDialog::new(tr("About DesignCraft"))
                .id_salt("about_dialog")
                .opened(Bind::bound(&mut opened))
                .backdrop(Backdrop::None)
                .closable(false)
                .outer_gesture(false)
                .close_on_enter(false)
                // Only the credit tabs resize: a dragged size stays through a tab change, and one taken from the narrow About
                // tab would leave the credit tables too narrow.
                .overlay(move |overlay| overlay.resizable(tab != 0))
                .least_width(if tab == 0 { LeastWidth::Dialog } else { LeastWidth::WideDialog })
                .buttons(vec![FooterButton::new(tr("  Close  ").trim().to_owned(), DialogRole::Cancel)]);
            crate::dialogs::framework::in_own_window(dialog, own, tab != 0)
                .show(ui, |ui, _| {
                    Stack::new().id_salt("about").fill_width().show(ui, |ui, _| {
                        let entries: Vec<Entry<String>> = ABOUT_TABS.iter().enumerate().map(|(i, l)| Entry::new(i.to_string(), tr(l))).collect();
                        let out = Segmented::new(tr("About DesignCraft"), Bind::given(tab.to_string()), &entries).id_salt("about_tabs").show(ui);
                        if let Some(picked) = out.events.committed().and_then(|v| v.parse::<u8>().ok()) {
                            next_tab = picked;
                        }
                        match tab {
                            1 => urls.extend(crate::credits::contributors_framework(ui, &lang)),
                            2 => crate::credits::models_framework(ui, &lang),
                            _ => about_page(ui, &lang, &mut open, &mut urls),
                        }
                    });
                })
                .output
        });
        app.ui.about_tab = next_tab;
        app.ui.pending_urls.extend(urls);
        if !opened || shown.inner.closed.is_some() || shown.inner.picked.is_some() {
            app.ui.about = false;
        }
        if let Some(k) = open {
            let _ = app.run(&format!("help.{k}"), json!({}));
        }
    }

    fn about_page(ui: &mut egui::Ui, lang: &str, open: &mut Option<&'static str>, urls: &mut Vec<String>) {
        let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
        Picture::painter("", ThumbAspect::SQUARE, move |cx, rect| paint_mark_in(cx.painter.ctx(), &cx.painter, rect, BRAND))
            .id_salt("about_mark")
            .extent(PictureSize::Thumb(ThumbSize::Large))
            .show(ui);
        // The channel's own name and version: DesignCraft (stable) or DesignCraft Nightly.
        let channel = crate::channel::current();
        let app_name = match channel {
            crate::channel::Channel::Stable => tr("DesignCraft"),
            crate::channel::Channel::NightlyV1 => channel.name().to_string(),
        };
        Text::new(app_name).role(TypeRole::Title).sizing(Sizing::FillWidth).show(ui);
        let version = format!("{} {}", tr("Version"), crate::channel::version());
        Row::new().id_salt("about_version_row").wrap(true).show(ui, |ui, _| {
            SelectableText::spans(tr("Version"), vec![Span::new(version.as_str()).muted()]).id_salt("about_version").multiline().show(ui);
            if Button::new(tr("Copy Version")).id_salt("about_copy_version").show(ui).clicked() {
                ui.ctx().copy_text(crate::channel::version().to_owned());
                announce(ui.ctx(), tr("Version copied"), Politeness::Polite);
            }
        });
        // A nightly build says which commit it was made from; the links below include Report an issue.
        if let Some(commit) = crate::channel::commit() {
            let short = commit.get(..12).unwrap_or(commit);
            Text::new(format!("nightly-v1 · {short}")).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
        }
        Text::new(tr("Page layout for print and screen — fast, open and scriptable.")).sizing(Sizing::FillWidth).show(ui);
        Text::new(tr("Part of the ArtCraft suite of open creative tools.")).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
        if discord_button(ui, tr("Join the ArtCraft Discord"), "about_discord") {
            *open = Some("discord");
        }
        Text::new(tr("discord.gg/artcraft — help, feedback and show-and-tell"))
            .role(TypeRole::Caption)
            .shade(Shade::Muted)
            .sizing(Sizing::FillWidth)
            .show(ui);
        Row::new().id_salt("about_links").wrap(true).show(ui, |ui, _| {
            for (text, key) in [("DesignCraft page", "appPage"), ("GitHub", "github"), ("getartcraft.com", "website"), ("Report an issue", "issues")]
            {
                if Link::new(tr(text)).url(links::get(key).unwrap_or_default().to_string()).id_salt(key).show(ui).clicked() {
                    *open = Some(key);
                }
            }
        });
        Divider::horizontal().show(ui);
        Text::new(tr("More ArtCraft apps")).role(TypeRole::BodyStrong).sizing(Sizing::FillWidth).show(ui);
        Row::new().id_salt("about_siblings").wrap(true).show(ui, |ui, _| {
            for (slug, name, what) in SIBLINGS {
                let url = format!("{}/apps/{slug}", links::WEBSITE);
                if Button::new((*name).to_owned()).id_salt(("about_sibling", *slug)).tooltip(format!("{} — {url}", tr(what))).show(ui).clicked() {
                    urls.push(url);
                }
            }
        });
        Text::new(tr("Open source. No telemetry.")).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
    }
}

/// The Join our Discord button as a framework component (see [`framework::discord_button`]).
pub fn discord_framework(ui: &mut egui::Ui, label: String, salt: &str) -> bool {
    framework::discord_button(ui, label, salt)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::{DesignApp, Rect, json, pos2, vec2};
    use egui::{Event, Key, Modifiers, OutputCommand, PointerButton, Pos2};
    use egui_kittest::kittest::{NodeT as _, Queryable as _};

    fn run_frame(app: &mut DesignApp, ctx: &egui::Context, events: Vec<Event>, native_menu_cmd: Option<&str>) -> egui::FullOutput {
        let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))), events, ..Default::default() };
        app.raw_input_hook(ctx, &mut input);
        let mut cmd = native_menu_cmd;
        let mut out = ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            if let Some(id) = cmd.take() {
                crate::menus::activate_native(app, &ctx, id, &serde_json::Value::Null);
            }
            app.logic(&ctx);
            app.ui(ui);
        });
        out.textures_delta.clear();
        out
    }

    fn click(app: &mut DesignApp, ctx: &egui::Context, pos: Pos2) {
        run_frame(app, ctx, vec![Event::PointerMoved(pos)], None);
        run_frame(app, ctx, vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }], None);
        run_frame(app, ctx, vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }], None);
    }

    fn copied_texts(out: &egui::FullOutput) -> Vec<String> {
        out.platform_output
            .commands
            .iter()
            .filter_map(|cmd| match cmd {
                OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn version_node_rect(out: &egui::FullOutput, expected_value: &str) -> Option<Rect> {
        let update = out.platform_output.accesskit_update.as_ref()?;
        let (_, node) = update.nodes.iter().find(|(_, node)| node.role() == egui::accesskit::Role::Label && node.value() == Some(expected_value))?;
        let b = node.bounds()?;
        Some(Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)))
    }

    #[test]
    fn about_version_is_selectable_and_copies_without_selecting_canvas() {
        let ctx = crate::test_window::context();
        ctx.enable_accesskit();
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("frame.create", json!({"rect": [36, 36, 200, 200]})).unwrap();
        app.run("edit.deselectAll", json!({})).unwrap();
        app.run("help.about", json!({})).unwrap();

        let expected = format!("Version {}", crate::channel::version());
        let mut out = run_frame(&mut app, &ctx, vec![], None);
        for _ in 0..5 {
            out = run_frame(&mut app, &ctx, vec![], None);
        }
        let rect = version_node_rect(&out, &expected).expect("About dialog exposes the Version label with bounds");

        // Clicking the version text focuses it; Select All + Copy copies the version text
        // without leaking Ctrl/Cmd+A to the document canvas behind the About dialog.
        click(&mut app, &ctx, pos2(rect.left() + 8.0, rect.center().y));
        run_frame(
            &mut app,
            &ctx,
            vec![
                Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND },
                Event::Key { key: Key::A, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::COMMAND },
            ],
            None,
        );
        let out = run_frame(&mut app, &ctx, vec![Event::Copy], None);
        assert_eq!(copied_texts(&out), vec![expected.clone()]);
        assert!(app.session.active().unwrap().selection.items.is_empty(), "Select All must not select canvas items behind About");

        // Dragging across the version text selects a slice and Copy copies it.
        let start = pos2(rect.left() + 4.0, rect.center().y);
        let end = pos2(rect.left() + 36.0, rect.center().y);
        run_frame(&mut app, &ctx, vec![Event::PointerMoved(start)], None);
        run_frame(
            &mut app,
            &ctx,
            vec![Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }],
            None,
        );
        run_frame(&mut app, &ctx, vec![Event::PointerMoved(end)], None);
        run_frame(
            &mut app,
            &ctx,
            vec![Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }],
            None,
        );
        let dragged = copied_texts(&run_frame(&mut app, &ctx, vec![Event::Copy], None));
        assert!(
            dragged.first().is_some_and(|s| !s.is_empty() && expected.starts_with(s) && s != &expected),
            "dragging selected a prefix slice of the version line: {dragged:?}"
        );

        // macOS native menu bar Select All and Copy also forward to the focused version text.
        run_frame(&mut app, &ctx, vec![], Some("edit.selectAll"));
        run_frame(&mut app, &ctx, vec![], None);
        run_frame(&mut app, &ctx, vec![], Some("edit.copy"));
        let native_out = run_frame(&mut app, &ctx, vec![], None);
        assert_eq!(copied_texts(&native_out), vec![expected]);
        assert!(app.session.active().unwrap().selection.items.is_empty(), "native Select All must not select canvas items behind About");
    }

    thread_local! {
        /// The window About opened in, the events its next pass gets, and what its last pass put on the clipboard and in
        /// the accessibility tree.
        static WINDOW: std::cell::RefCell<(Option<egui::ViewportId>, Vec<Event>, Vec<String>, Option<egui::FullOutput>)> =
            const { std::cell::RefCell::new((None, Vec::new(), Vec::new(), None)) };
    }

    /// Every window's facts, as eframe gives them: the dialog's window, once open, has the keyboard.
    fn windows(child: Option<egui::ViewportId>) -> egui::ViewportIdMap<egui::ViewportInfo> {
        let mut all = egui::ViewportIdMap::default();
        all.insert(egui::ViewportId::ROOT, egui::ViewportInfo { focused: Some(child.is_none()), ..Default::default() });
        if let Some(child) = child {
            all.insert(child, egui::ViewportInfo { focused: Some(true), ..Default::default() });
        }
        all
    }

    /// The menu bar's Select All and Copy act on the focused Version text of About in an OS window of its own, whose
    /// focus and input are that window's, and they and Insert Em Space leave the document behind it alone.
    #[test]
    fn menu_bar_select_all_and_copy_reach_a_field_in_a_dialogs_own_window() {
        let ctx = crate::test_window::context();
        ctx.set_embed_viewports(false);
        ctx.enable_accesskit();
        // A renderer like eframe's: the dialog window's pass runs inside the main window's, with that window's input.
        egui::Context::set_immediate_viewport_renderer(|ctx, viewport| {
            let this = viewport.ids.this;
            let events = WINDOW.with(|w| {
                let mut w = w.borrow_mut();
                w.0 = Some(this);
                std::mem::take(&mut w.1)
            });
            let mut raw = egui::RawInput {
                viewport_id: this,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(700.0, 600.0))),
                max_texture_side: Some(8192),
                events,
                ..Default::default()
            };
            raw.viewports = windows(Some(this));
            let mut cb = viewport.viewport_ui_cb;
            let mut out = ctx.run_ui(raw, |ui| cb(ui));
            out.textures_delta.clear();
            WINDOW.with(|w| {
                let mut w = w.borrow_mut();
                w.2.extend(copied_texts(&out));
                w.3 = Some(out);
            });
        });
        let frame = |app: &mut DesignApp, native_menu_cmd: Option<&str>| {
            let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))), ..Default::default() };
            input.viewports = windows(WINDOW.with(|w| w.borrow().0));
            app.raw_input_hook(&ctx, &mut input);
            let mut cmd = native_menu_cmd;
            ctx.run_ui(input, |ui| {
                let ctx = ui.ctx().clone();
                if let Some(id) = cmd.take() {
                    crate::menus::activate_native(app, &ctx, id, &serde_json::Value::Null);
                }
                app.logic(&ctx);
                app.ui(ui);
            })
            .drop_without_applying_deltas();
        };
        let in_window = |app: &mut DesignApp, events: Vec<Event>| {
            WINDOW.with(|w| w.borrow_mut().1 = events);
            frame(app, None);
        };

        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("frame.create", json!({"rect": [36, 36, 200, 200]})).unwrap();
        app.run("edit.deselectAll", json!({})).unwrap();
        app.run("help.about", json!({})).unwrap();
        for _ in 0..6 {
            frame(&mut app, None);
        }
        assert!(WINDOW.with(|w| w.borrow().0.is_some()), "About opens in a window of its own");
        let expected = format!("Version {}", crate::channel::version());
        let rect = WINDOW
            .with(|w| w.borrow().3.as_ref().and_then(|out| version_node_rect(out, &expected)))
            .expect("About's window exposes the Version label with bounds");

        let at = pos2(rect.left() + 8.0, rect.center().y);
        in_window(&mut app, vec![Event::PointerMoved(at)]);
        in_window(&mut app, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        in_window(&mut app, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        WINDOW.with(|w| w.borrow_mut().2.clear());

        frame(&mut app, Some("edit.selectAll"));
        frame(&mut app, None);
        frame(&mut app, Some("edit.copy"));
        frame(&mut app, None);
        assert_eq!(WINDOW.with(|w| w.borrow().2.clone()), vec![expected], "Copy copies the whole Version text");
        assert!(app.session.active().unwrap().selection.items.is_empty(), "Select All leaves the canvas behind About alone");

        let story = app.run("frame.create", json!({"rect": [36, 260, 300, 400], "content": "text", "text": "ab"})).unwrap()["story"].clone();
        app.run("text.select", json!({"story": story, "anchor": 1, "focus": 1})).unwrap();
        frame(&mut app, Some("app.insertEmSpace"));
        frame(&mut app, None);
        let doc = &app.session.doc().unwrap().doc;
        let text = &doc.story(designcraft_doc::StoryId(story.as_u64().unwrap())).unwrap().text;
        assert_eq!(text, "ab", "Insert Em Space types nothing at the canvas caret behind About");
    }

    #[test]
    fn about_version_accessible_and_tab_passes_over() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("help.about", json!({})).unwrap();
        let mut h = crate::test_window::open(app, vec2(1280.0, 900.0));

        let expected = format!("Version {}", crate::channel::version());
        let version = h.get_by(|n| n.role() == egui::accesskit::Role::Label && n.value().as_deref() == Some(expected.as_str()));
        assert_eq!(version.accesskit_node().label().as_deref(), Some("Version"));
        assert!(version.rect().width() > 0.0 && version.rect().height() > 0.0);

        // Tabbing through the dialog passes over the read-only version text and reaches Copy Version without trapping focus.
        let mut reached_copy = false;
        for _ in 0..8 {
            h.key_press(Key::Tab);
            h.run_steps(2);
            let version = h.get_by(|n| n.role() == egui::accesskit::Role::Label && n.value().as_deref() == Some(expected.as_str()));
            assert!(!version.is_focused(), "Tab passes over read-only SelectableText");
            if h.get_by_role_and_label(egui::accesskit::Role::Button, "Copy Version").is_focused() {
                reached_copy = true;
            }
        }
        assert!(reached_copy, "Tab reaches the Copy Version button");
    }

    fn focused_button_label(out: &egui::FullOutput) -> Option<String> {
        let update = out.platform_output.accesskit_update.as_ref()?;
        update
            .nodes
            .iter()
            .find(|(id, node)| *id == update.focus && node.role() == egui::accesskit::Role::Button)
            .and_then(|(_, node)| node.label().map(str::to_owned))
    }

    fn status_texts(out: &egui::FullOutput) -> Vec<String> {
        let Some(update) = out.platform_output.accesskit_update.as_ref() else {
            return Vec::new();
        };
        update
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == egui::accesskit::Role::Status)
            .filter_map(|(_, node)| node.label().or_else(|| node.value()).map(str::to_owned))
            .collect()
    }

    #[test]
    fn about_copy_version_works_by_keyboard_without_selecting_canvas() {
        let ctx = crate::test_window::context();
        ctx.enable_accesskit();
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("frame.create", json!({"rect": [36, 36, 200, 200]})).unwrap();
        app.run("edit.deselectAll", json!({})).unwrap();
        app.run("help.about", json!({})).unwrap();

        let mut out = run_frame(&mut app, &ctx, vec![], None);
        for _ in 0..5 {
            out = run_frame(&mut app, &ctx, vec![], None);
        }

        // Reach Copy Version strictly via keyboard Tab navigation with no pointer input.
        let mut reached = false;
        for _ in 0..16 {
            if focused_button_label(&out).as_deref() == Some("Copy Version") {
                reached = true;
                break;
            }
            let _ = run_frame(
                &mut app,
                &ctx,
                vec![
                    Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
                    Event::Key { key: Key::Tab, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
                ],
                None,
            );
            out = run_frame(&mut app, &ctx, vec![], None);
        }
        assert!(reached, "keyboard Tab reaches the Copy Version button in About");

        // Activating Copy Version by keyboard copies the full version, announces confirmation,
        // keeps About open, and leaves the document selection behind About untouched.
        let pressed = run_frame(
            &mut app,
            &ctx,
            vec![
                Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
                Event::Key { key: Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
            ],
            None,
        );
        let settled = run_frame(&mut app, &ctx, vec![], None);
        let copied: Vec<String> = copied_texts(&pressed).into_iter().chain(copied_texts(&settled)).collect();
        assert_eq!(copied, vec![crate::channel::version().to_owned()]);
        assert!(
            status_texts(&pressed).iter().chain(status_texts(&settled).iter()).any(|s| s.contains("Version copied")),
            "Copy Version announces spoken confirmation in the live status region"
        );
        assert!(app.ui.about, "activating Copy Version keeps the About dialog open");
        assert!(app.session.active().unwrap().selection.items.is_empty(), "keyboard Copy Version must not select canvas items behind About");
    }
}
