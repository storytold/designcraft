use super::{DesignApp, Tokens, Value, block, json, sel_info, sub, units, vec2};
use crate::app::file_dialogs::Bound;

mod sort;

/// Whether a Links action button was activated.
struct LinkButton {
    clicked: bool,
}

/// A Links action: `(kind, id, action)` names its target (an asset, a story, the document) and what it does.
type LinkAction<'a> = (&'a str, u64, &'a str);

/// A Links action button labelled `label` (translated here), tipped `tip` (translated by the caller) when given.
fn link_button(app: &DesignApp, ui: &mut egui::Ui, key: LinkAction<'_>, label: &str, tip: Option<&str>, enabled: bool) -> LinkButton {
    let (kind, target, action) = key;
    // Keep document and actual asset/story identity explicit, independent of translated labels.
    let uid = app.session.active().map(|st| st.uid);
    let id = ui.make_persistent_id(("links_action", uid, (kind, target), action));
    let label = crate::i18n::tr(&app.ui.language, label);
    use craft_ui_widgets::contract::{Props as _, Show as _};
    let mut button = craft_ui_widgets::buttons::Button::new(label.to_owned()).id(id).enabled(enabled);
    if let Some(tip) = tip {
        button = button.tooltip(tip.to_owned());
    }
    let out = button.show(ui);
    // SDK activation is authoritative: egui's extra click rule need not match it.
    LinkButton { clicked: out.clicked() }
}

/// Links: status (missing / modified / embedded), page and effective resolution of every placed
/// graphic and linked text file; Relink, Go To Link, Update Link, Embed Link for the chosen row.
pub fn links_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
    // The installed runtime owns Escape and exposes it as an untaken window Cancel, so
    // egui's raw key_pressed no longer sees it. Give only our existing confirmation that
    // real event; never invent a key, bypass a popup, or confirm/replace the story here.
    if app.ui.dialog.as_ref().is_some_and(|d| d.id == "updateLink") && !egui::Popup::is_any_open(ui.ctx()) {
        use craft_ui_widgets::runtime::keys::{Intent, with_window_intents};
        if with_window_intents(ui.ctx(), crate::i18n::is_rtl(&app.ui.language), |keys| keys.take(Intent::Cancel)) {
            crate::dialogs::cancel(app);
        }
    }
    framework::links_body(app, ui)
}

/// The placed graphics and linked text files the Links panel lists, and whether their statuses could not be checked;
/// `None` without a document.
fn link_rows(app: &mut DesignApp, ui: &egui::Ui) -> Option<(std::sync::Arc<Vec<Value>>, bool)> {
    let st = app.session.active()?;
    // Whether a linked file is still there and unchanged is asked of the file system, and a
    // network path may take an operating-system timeout to answer: native builds list the links
    // from the document and take their statuses from a check on a background worker.
    #[cfg(not(target_arch = "wasm32"))]
    let refresh = {
        let doc = std::sync::Arc::clone(&st.doc);
        let snapshot = crate::links_worker::Snapshot {
            key: crate::links_worker::Key::new(st.uid, &doc, st.path.as_deref()),
            doc: std::sync::Arc::clone(&doc),
            cache: std::sync::Arc::clone(&app.session.cache),
            document: st.path.as_ref().map(std::path::PathBuf::from),
        };
        let refresh = app.links_worker.rows(ui.ctx(), snapshot);
        // A file the check read and found unchanged isn't read again, in this session or the next.
        if !refresh.verified.is_empty() {
            designcraft_engine::cmd::remember_link_files(&mut app.session, &doc, &refresh.verified);
        }
        refresh
    };
    #[cfg(not(target_arch = "wasm32"))]
    let rows = std::sync::Arc::clone(&refresh.values);
    // Web builds have no filesystem to wait for: the list is refreshed at most twice a second.
    #[cfg(target_arch = "wasm32")]
    let rows = {
        let key = egui::Id::unique("links_panel");
        let now = ui.input(|i| i.time);
        let rev = (st.uid, st.revision);
        let cached: Option<(f64, (u64, u64), Vec<Value>)> = ui.data(|d| d.get_temp(key));
        match cached {
            Some((at, r, rows)) if r == rev && now - at < 0.5 => rows,
            _ => {
                let rows = app.session.execute("links.list", &json!({})).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
                ui.data_mut(|d| d.insert_temp(key, (now, rev, rows.clone())));
                rows
            }
        }
    };
    #[cfg(target_arch = "wasm32")]
    let rows = std::sync::Arc::new(rows);
    #[cfg(not(target_arch = "wasm32"))]
    let unavailable = refresh.unavailable;
    #[cfg(target_arch = "wasm32")]
    let unavailable = false;
    Some((rows, unavailable))
}

/// The Links actions under the list: Relink…, Go To, Update and Embed (or Unlink, Unembed…) for the chosen row, then
/// Relink to Folder….
fn link_actions(app: &mut DesignApp, ui: &mut egui::Ui, rows: &[Value], chosen: Option<u64>, item: Option<u64>) {
    ui.horizontal_wrapped(|ui| {
        let Some(aid) = chosen else {
            note(ui, crate::i18n::tr(&app.ui.language, "Choose a link."));
            return;
        };
        // A linked text file is addressed by its story.
        let is_text = rows.iter().any(|r| r["story"].as_u64() == Some(aid));
        let kind = if is_text { "story" } else { "asset" };
        let target = if is_text { json!({"story": aid}) } else { json!({"asset": aid}) };
        let (scope, id) = item.map_or((kind, aid), |id| ("item", id));
        let placement = item.map_or_else(|| target.clone(), |id| json!({"item": id}));
        // A browser hands over the chosen files' bytes, not paths: they arrive through the inbox.
        let browser = app.services.open_async.is_some();
        let unsupported = browser && item.is_some();
        let tip = unsupported.then(|| crate::i18n::tr(&app.ui.language, "Relink a single placement in the desktop app"));
        if link_button(app, ui, (scope, id, "relink"), "Relink…", tip, !unsupported).clicked {
            if browser {
                // A linked text story is read from its path, which a browser doesn't give: say so rather than ignore
                // the click.
                if is_text {
                    app.status(crate::i18n::tr(&app.ui.language, "A linked text file can't be relinked in the browser"));
                } else {
                    app.request_files(&format!("relink:{aid}"));
                }
            } else {
                relink_link(app, aid, is_text, item);
            }
        }
        if link_button(app, ui, (scope, id, "go_to"), "Go To", None, true).clicked {
            let _ = app.run("links.goTo", placement);
        }
        let row = rows.iter().find(|r| r["asset"].as_u64() == Some(aid));
        let status = row.and_then(|r| r["status"].as_str()).unwrap_or("");
        let edited = rows.iter().any(|r| r["story"].as_u64() == Some(aid) && r["edited"].as_bool() == Some(true));
        let edited_tip = crate::i18n::tr(&app.ui.language, "This story was edited in the layout: you'll be asked before those edits are replaced");
        // A graphic is updated only when its file changed; a linked story can always be imported again.
        let update = link_button(app, ui, (kind, aid, "update"), "Update", edited.then_some(edited_tip), is_text || status == "modified");
        if update.clicked {
            update_links(app, target.clone());
        }
        if is_text {
            if link_button(app, ui, ("story", aid, "unlink"), "Unlink", None, true).clicked {
                let _ = app.run("links.embed", target.clone());
            }
        } else if status == "embedded" {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let tip = crate::i18n::tr(&app.ui.language, "Keep the graphic in a file and link to it");
                if link_button(app, ui, ("asset", aid, "unembed"), "Unembed\u{2026}", Some(tip), true).clicked {
                    app.unembed_link(aid);
                }
            }
        } else {
            let tip = crate::i18n::tr(&app.ui.language, "Copy the file into the document");
            let embed = link_button(app, ui, ("asset", aid, "embed"), "Embed", Some(tip), !matches!(status, "missing" | "modified"));
            if embed.clicked
                && let Err(e) = app.run("links.embed", target.clone())
            {
                app.status_error("Embed", e);
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        // The folder holding the moved graphics: missing links are looked up there by name. In a browser, which hands
        // over files rather than paths, the folder's files are chosen instead.
        let browser = app.services.open_async.is_some();
        // A linked story's id is not an asset id: only a graphic row picks the starting folder.
        let chosen_graphic = chosen.filter(|aid| rows.iter().any(|r| r["asset"].as_u64() == Some(*aid)));
        let tip = crate::i18n::tr(&app.ui.language, "Choose the folder holding the moved graphics");
        if link_button(app, ui, ("document", 0, "relink_folder"), "Relink to Folder…", Some(tip), true).clicked {
            if browser {
                app.request_files("relinkFiles");
            } else if let Err(e) = relink_to_folder(app, chosen_graphic) {
                app.status_error("Relink", e);
            }
        }
        // Every graphic whose file changed, and every linked text file that did, in one undo step. The panel offers it
        // only when something changed, so it never replaces content the user hasn't seen flagged.
        let any_modified = rows.iter().any(|r| r["status"] == "modified");
        let tip = crate::i18n::tr(&app.ui.language, "Reload every link whose file has changed");
        if link_button(app, ui, ("document", 0, "update_all"), "Update All", Some(tip), any_modified).clicked {
            update_links(app, json!({}));
        }
        link_options(app, ui, rows, chosen);
    });
}

/// What a Link Options row asked for.
enum LinkOption {
    /// Relink File Extension… for the graphic.
    Extension(u64),
    FindMissing,
    /// Unlink the graphic: its id, whether to ask first (its file is missing and it is not auto-embedded) and its name.
    Unlink(u64, bool, String),
    /// Search for Missing Links in the Chosen Folder, turned on or off.
    SearchFolder(bool),
}

/// The Link Options menu button at the end of the Relink to Folder… row, and its menu: Relink File
/// Extension…, Find Missing Links…, Unlink, and the check item Search for Missing Links in the
/// Chosen Folder, which Relink… and Relink to Folder… follow. The menu gives the focus back to its
/// button when it closes.
fn link_options(app: &mut DesignApp, ui: &mut egui::Ui, rows: &[Value], chosen: Option<u64>) {
    use craft_ui_widgets::buttons::IconButton;
    use craft_ui_widgets::contract::{PopupKind, Props as _, Show as _, ShowContainer as _, Trigger};
    use craft_ui_widgets::display::Divider;
    use craft_ui_widgets::menu::{Menu, MenuItem};
    use craft_ui_widgets::primitives::IconSpec;
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    // A graphic's row; a linked text file's row has a story instead.
    let graphic = chosen.and_then(|aid| rows.iter().find(|r| r["asset"].as_u64() == Some(aid)));
    // An auto-embedded graphic keeps its full bytes even when its file is missing, so it unlinks without asking.
    let graphic = graphic.map(|r| {
        let ask = r["status"] == "missing" && r["autoEmbedded"] != true;
        (r["asset"].as_u64().unwrap_or_default(), r["status"].as_str().unwrap_or_default(), r["name"].as_str().unwrap_or_default(), ask)
    });
    // A browser hands over files, not paths: nothing can be looked up by name there.
    let browser = app.services.open_async.is_some() || cfg!(target_arch = "wasm32");
    let any_missing = rows.iter().any(|r| r["asset"].is_u64() && r["status"] == "missing" && r["autoEmbedded"] != true);
    let search_folder = app.ui.relink_search_folder;
    let label = tr("Link Options");
    let uid = app.session.active().map(|st| st.uid);
    let opener = IconButton::new(IconSpec::svg(crate::icons::id("menu")))
        .id_salt(("links_options", uid))
        .size(craft_theme::ControlSize::Sm)
        .label(label.clone())
        .tooltip(label.clone())
        .popup(PopupKind::Menu)
        .show(ui);
    let shown = Menu::new(label).id_salt(("links_options_menu", uid)).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
        let mut picked = None;
        let desktop_only = tr(crate::dialogs::relink_forms::NEEDS_DESKTOP);
        let mut extension = MenuItem::new(tr("Relink File Extension…")).id_salt("relink_extension").enabled(graphic.is_some() && !browser);
        let mut find = MenuItem::new(tr("Find Missing Links…")).id_salt("find_missing").enabled(any_missing && !browser);
        if browser {
            extension = extension.disabled_reason(desktop_only.clone());
            find = find.disabled_reason(desktop_only);
        }
        if extension.show(ui).ran
            && let Some((aid, _, _, _)) = graphic
        {
            picked = Some(LinkOption::Extension(aid));
        }
        if find.show(ui).ran {
            picked = Some(LinkOption::FindMissing);
        }
        // An embedded graphic has no link to drop, and a status still being checked can't yet tell whether to ask.
        let unlinkable = graphic.filter(|(_, status, _, _)| !matches!(*status, "embedded" | "checking"));
        if MenuItem::new(tr("Unlink")).id_salt("unlink").enabled(unlinkable.is_some()).show(ui).ran
            && let Some((aid, _, name, ask)) = unlinkable
        {
            picked = Some(LinkOption::Unlink(aid, ask, name.to_owned()));
        }
        Divider::horizontal().show(ui);
        // The browser relinks only the missing graphics, from files it is handed, and can't look
        // for the others: the setting would change nothing there.
        let mut search_item =
            MenuItem::new(tr("Search for Missing Links in the Chosen Folder")).id_salt("search_folder").check(search_folder).enabled(!browser);
        if browser {
            search_item = search_item.disabled_reason(tr(crate::dialogs::relink_forms::NEEDS_DESKTOP));
        }
        if search_item.show(ui).ran {
            picked = Some(LinkOption::SearchFolder(!search_folder));
        }
        picked
    });
    let result = match shown.inner.flatten() {
        None => return,
        Some(LinkOption::Extension(aid)) => app.run("links.relinkExtensionDialog", json!({"asset": aid})).map_err(|e| ("Relink File Extension", e)),
        Some(LinkOption::FindMissing) => app.run("links.findMissingDialog", json!({})).map_err(|e| ("Find Missing Links", e)),
        Some(LinkOption::Unlink(aid, true, name)) => {
            let uid = app.session.active().map_or(0, |st| st.uid);
            app.ui.dialog = Some(crate::dialogs::relink_forms::unlink_question(uid, aid, &name));
            Ok(Value::Null)
        }
        // Its error is already in the status line.
        Some(LinkOption::Unlink(aid, false, _)) => crate::dialogs::relink_forms::run_unlink(app, aid).or(Ok(Value::Null)),
        Some(LinkOption::SearchFolder(on)) => {
            app.run("links.searchChosenFolder", json!({"on": on})).map_err(|e| ("Search for Missing Links in the Chosen Folder", e))
        }
    };
    if let Err((feature, e)) = result {
        app.status_error(feature, e);
    }
}

/// Relink… on the desktop: asks for the new file of graphic `aid` (linked story `aid` when
/// `is_text`), starting where Preferences › File Handling › Default Relink Folder says. With Link
/// Options › Search for Missing Links in the Chosen Folder on, a graphic's relink also relinks the
/// other missing graphics found beside the new file (`findOthers`), and the status line says how
/// many. With `item`, only that placement of the graphic takes the new file.
pub(super) fn relink_link(app: &mut DesignApp, aid: u64, is_text: bool, item: Option<u64>) {
    let mut target = match item {
        Some(id) => json!({"item": id}),
        None if is_text => json!({"story": aid}),
        None => json!({"asset": aid}),
    };
    if !is_text && app.ui.relink_search_folder {
        target["findOthers"] = json!(true);
    }
    let start = app.relink_start_folder((!is_text).then_some(aid));
    let asked = app.ask_open_at("relink", Bound::Document, start, move |app, path| {
        app.remember_relink_pick(&path);
        if let Ok(r) = app.run("links.relink", crate::app::file_dialogs::with_path(&target, "path", path)) {
            crate::dialogs::relink_forms::relink_status(app, &r);
        }
        Ok(Value::Null)
    });
    if let Err(e) = asked {
        app.status_error("Relink", e);
    }
}

/// A small dim note ("Choose a link."), in the framework's faint text.
fn note(ui: &mut egui::Ui, text: &str) {
    use craft_ui_widgets::contract::Show as _;
    craft_ui_widgets::display::Text::new(text.to_owned()).shade(craft_ui_widgets::display::Shade::Faint).show(ui);
}

/// How a link's status reads: its words and its tone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusTone {
    Bad,
    Warn,
    Dim,
    Good,
}

/// The words (to translate) and tone of the link status `status`.
fn status_look(status: &str) -> (&'static str, StatusTone) {
    match status {
        "missing" => ("\u{26A0} Missing", StatusTone::Bad),
        "modified" => ("\u{25B2} Modified", StatusTone::Warn),
        "embedded" => ("Embedded", StatusTone::Dim),
        "checking" => ("Checking\u{2026}", StatusTone::Dim),
        "tooLarge" => ("Too large to check", StatusTone::Warn),
        _ => ("OK", StatusTone::Good),
    }
}

/// A link row's first use, as the Page · PPI column shows it ("3 · 240 ppi (+1)", or "unused"), and whether its
/// effective resolution is low for print (flagged like the Preflight check).
fn use_info(language: &str, r: &Value) -> (String, bool) {
    let uses = r["uses"].as_array().cloned().unwrap_or_default();
    let info = match uses.first() {
        Some(u) => {
            let page = u["page"].as_str().unwrap_or("PB");
            let ppi = u["ppi"].as_f64().map(|p| format!(" · {p:.0} ppi")).unwrap_or_default();
            let more = if uses.len() > 1 { format!(" (+{})", uses.len() - 1) } else { String::new() };
            format!("{page}{ppi}{more}")
        }
        None => crate::i18n::tr(language, "unused").into(),
    };
    let low = uses.first().and_then(|u| u["ppi"].as_f64()).is_some_and(|p| p < 150.0);
    (info, low)
}

/// Thumbnail edge in the Links panel, in points.
const THUMB: f32 = 28.0;

/// Paints in `rect` chain links for a linked graphic, a page with a folded corner for an embedded one.
fn paint_storage(p: &egui::Painter, rect: egui::Rect, linked: bool, color: egui::Color32) {
    let stroke = egui::Stroke::new(1.3, color);
    let c = rect.center();
    if linked {
        let link = |center: egui::Pos2| egui::Rect::from_center_size(center, vec2(8.0, 5.0));
        p.rect_stroke(link(c + vec2(-2.0, 2.0)), 2.5, stroke, egui::StrokeKind::Inside);
        p.rect_stroke(link(c + vec2(2.0, -2.0)), 2.5, stroke, egui::StrokeKind::Inside);
    } else {
        let body = egui::Rect::from_center_size(c, vec2(9.0, 12.0));
        let fold = 3.5;
        let pts =
            vec![body.left_top(), body.right_top() + vec2(-fold, 0.0), body.right_top() + vec2(0.0, fold), body.right_bottom(), body.left_bottom()];
        p.add(egui::Shape::closed_line(pts, stroke));
        p.line_segment([body.right_top() + vec2(-fold, 0.0), body.right_top() + vec2(-fold, fold)], stroke);
        p.line_segment([body.right_top() + vec2(-fold, fold), body.right_top() + vec2(0.0, fold)], stroke);
    }
}

/// The proxy of a linked graphic, drawn small. `None` when the graphic has no proxy or it can't be
/// decoded; the answer is kept per proxy so a failed decode isn't retried every frame.
fn proxy_thumb(ctx: &egui::Context, uid: u64, doc: &designcraft_doc::Document, asset: u64) -> Option<egui::TextureHandle> {
    let proxy = doc.assets.get(&designcraft_doc::AssetId(asset))?.proxy.as_ref()?;
    let key = egui::Id::NULL.with(("links_thumb", uid, asset, proxy.data.key().0));
    if let Some(cached) = ctx.data(|d| d.get_temp::<Option<egui::TextureHandle>>(key)) {
        return cached;
    }
    let tex = designcraft_render::images::decoded(&proxy.data, 0).and_then(|pm| {
        let (w, h) = (pm.width() as usize, pm.height() as usize);
        if w == 0 || h == 0 {
            return None;
        }
        // Nearest-neighbour reduction to the thumbnail's size at twice the density.
        let k = f64::from(2.0 * THUMB) / w.max(h) as f64;
        let (tw, th) = (((w as f64 * k) as usize).clamp(1, w), ((h as f64 * k) as usize).clamp(1, h));
        let src = pm.data_as_u8_slice();
        let mut px: Vec<u8> = Vec::with_capacity(tw * th * 4);
        for y in 0..th {
            for x in 0..tw {
                let i = ((y * h / th) * w + x * w / tw) * 4;
                let c = src.get(i..i + 4)?;
                px.extend_from_slice(c);
            }
        }
        Some(ctx.load_texture(format!("links-thumb-{asset}"), egui::ColorImage::from_rgba_premultiplied([tw, th], &px), egui::TextureOptions::LINEAR))
    });
    ctx.data_mut(|d| d.insert_temp(key, tex.clone()));
    tex
}

impl DesignApp {
    /// Unembed Link: the graphic is linked to its original file when that still holds the same
    /// bytes, else to a copy written into a folder the user picks.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn unembed_link(&mut self, asset: u64) {
        if self.run("links.unembed", json!({"asset": asset})).is_ok() {
            return;
        }
        let asked = self.ask_folder("Choose a folder for the linked file", Bound::Document, move |app, dir| {
            app.run("links.unembed", json!({"asset": asset, "dir": dir})).inspect_err(|e| app.status_error("Unembed", e))
        });
        if let Err(e) = asked {
            self.status_error("Unembed", e);
        }
    }
}

/// Relink to Folder: asks for the folder holding the moved graphics, starting where a relink of
/// the chosen graphic `asset` would, and looks links up there by name: the missing ones while Link
/// Options › Search for Missing Links in the Chosen Folder is on, else every graphic.
pub(crate) fn relink_to_folder(app: &mut DesignApp, asset: Option<u64>) -> Result<Value, String> {
    let title = crate::i18n::tr(&app.ui.language, "Relink to Folder").to_string();
    let start = app.relink_start_folder(asset);
    app.ask_folder_at(&title, Bound::Document, start, |app, dir| {
        app.remember_relink_pick(&dir);
        let missing_only = app.ui.relink_search_folder;
        if let Ok(v) = app.run("links.relinkFolder", json!({"dir": dir, "missingOnly": missing_only})) {
            crate::dialogs::relink_forms::relink_folder_status(app, &v);
        }
        Ok(Value::Null)
    })
}

/// Update Link from the Links panel or the menu (`{asset}`, `{story}`, or `{}` for all): asks
/// first when a linked text story edited in the layout would lose those edits, as InDesign's
/// Links panel does. The `links.update` command itself doesn't ask (as in InDesign scripting).
pub fn update_links(app: &mut DesignApp, target: Value) {
    let edited = edited_linked_stories(app, &target);
    if edited.is_empty() {
        let _ = run_update_links(app, target);
    } else {
        let files = edited.join(", ");
        app.ui.dialog = Some(crate::dialogs::Dialog::new("updateLink", json!({"target": target, "files": files})));
    }
}

/// The names of the linked text files `links.update target` would read again over edits made
/// in the layout: stories edited here whose files changed too.
pub(crate) fn edited_linked_stories(app: &mut DesignApp, target: &Value) -> Vec<String> {
    let one = target.get("story").and_then(Value::as_u64);
    let all = one.is_none() && target.get("asset").is_none();
    let wanted = |r: &Value| (all || (one.is_some() && r["story"].as_u64() == one)) && r["edited"] == true;
    // Which linked stories were edited in the layout is in the document. Only when one was are
    // the files asked whether it changed too: `links.list` asks every linked file, on this
    // thread, and a share that doesn't answer would hold up every other update.
    let any_edited = app.session.active().is_some_and(|st| {
        let document = st.path.as_deref().map(std::path::Path::new);
        designcraft_engine::cmd::preview_document_links(&st.doc, &app.session.cache, document).iter().any(wanted)
    });
    if !any_edited {
        return Vec::new();
    }
    let rows = app.session.execute("links.list", &json!({})).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
    rows.iter().filter(|r| wanted(r) && r["status"] == "modified").filter_map(|r| r["name"].as_str().map(str::to_owned)).collect()
}

/// Run `links.update`; its first warning goes to the status bar.
pub(crate) fn run_update_links(app: &mut DesignApp, target: Value) -> Result<Value, String> {
    let r = app.run("links.update", target)?;
    if let Some(w) = r["warnings"].as_array().and_then(|w| w.first()).and_then(Value::as_str) {
        app.status(w.to_string());
    }
    Ok(r)
}

pub fn info_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::info_panel(app, ui)
}

/// The Info panel's lines: the selection's position, size, fill and stroke, or the document's page, story and item
/// counts (none without a document).
fn info_lines(app: &mut DesignApp) -> Vec<String> {
    let u = units(app);
    match sel_info(app) {
        Some(i) => {
            let f = |v: f64| designcraft_geom::format_measure(v, u);
            vec![
                format!("X: {}   Y: {}", f(i.page_rect.x0), f(i.page_rect.y0)),
                format!("W: {}   H: {}", f(i.page_rect.width()), f(i.page_rect.height())),
                format!("{}: {}   {}: {}", crate::i18n::tr(&app.ui.language, "Fill"), i.fill, crate::i18n::tr(&app.ui.language, "Stroke"), i.stroke),
            ]
        }
        None => app
            .session
            .active()
            .map(|st| {
                format!(
                    "{} · {} · {}",
                    crate::i18n::count_label(&app.ui.language, "pages", st.doc.page_count()),
                    crate::i18n::count_label(&app.ui.language, "stories", st.doc.stories.len()),
                    crate::i18n::count_label(&app.ui.language, "items", st.doc.all_items().len())
                )
            })
            .into_iter()
            .collect(),
    }
}

/// The Info panel's last line: how long the canvas took to render.
fn render_line(app: &DesignApp) -> String {
    format!("{} {:.1} ms", crate::i18n::tr(&app.ui.language, "Render"), app.perf.render_ms)
}

/// The Links and Info panels on the craft UI framework: the same rows and actions as the native bodies above,
/// every control and label a framework component. The action buttons and issue rows were already the framework's
/// (`link_button`).
mod framework {
    use super::{
        DesignApp, StatusTone, THUMB, Tokens, Value, block, info_lines, json, link_actions, link_button, link_rows, paint_storage, proxy_thumb,
        render_line, status_look, sub, use_info, vec2,
    };
    use craft_behavior::Proposal;
    use craft_theme::variant::Tone;
    use craft_theme::{ControlSize, Emphasis};
    use craft_ui_widgets::buttons::Button;
    use craft_ui_widgets::contract::{Props as _, Show as _};
    use craft_ui_widgets::display::{Badge, Divider, Elide, Icon, Shade, Text};
    use craft_ui_widgets::primitives::{Glyph, IconSpec};
    use craft_ui_widgets::style::{TypeRole, UiTokens, Variant};
    use egui::{Rect, pos2};

    /// A linked graphic's proxy, drawn small, as a framework glyph.
    #[derive(craft_ui::contract::MemoProps)]
    struct Thumb(#[memo_props(hash = "a texture id is a plain key; the handle stays in the context's cache")] egui::TextureId);

    impl Glyph for Thumb {
        fn paint(&self, painter: &egui::Painter, _tokens: &UiTokens, rect: Rect, _color: egui::Color32, _mirrored: bool) {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(self.0, rect, uv, egui::Color32::WHITE);
        }
    }

    /// Chain links for a linked graphic, a page with a folded corner for an embedded one, as a framework glyph.
    #[derive(craft_ui::contract::MemoProps)]
    struct Storage(bool);

    impl Glyph for Storage {
        fn paint(&self, painter: &egui::Painter, _tokens: &UiTokens, rect: Rect, color: egui::Color32, _mirrored: bool) {
            paint_storage(painter, rect, self.0, color);
        }
    }

    /// The framework tone of a link status.
    fn tone(t: StatusTone) -> Tone {
        match t {
            StatusTone::Bad => Tone::Bad,
            StatusTone::Warn => Tone::Warn,
            StatusTone::Dim => Tone::Neutral,
            StatusTone::Good => Tone::Good,
        }
    }

    /// Small secondary text at `at` (or in the flow).
    fn small(ui: &mut egui::Ui, at: Option<Rect>, text: &str, shade: Shade, tone: Option<Tone>) {
        let mut shown = Text::new(text.to_owned()).role(TypeRole::Caption).shade(shade);
        if let Some(tone) = tone {
            shown = shown.tone(tone);
        }
        match at {
            Some(at) => shown.elide(Elide::End).show_at(ui, at),
            None => shown.show(ui),
        };
    }

    /// The gap between the Links columns.
    const COLUMN_GAP: f32 = 8.0;
    /// The room the storage glyph and its gap take before a status chip.
    const STORAGE_W: f32 = 18.0;
    /// The least width of the Name column, thumbnail included.
    const NAME_MIN: f32 = 60.0;
    /// The height of the column headers, which are buttons.
    const HEADER_H: f32 = 20.0;

    /// A link status chip: its words in a soft badge of the status tone.
    fn status_badge(words: &str, look: StatusTone) -> Badge {
        Badge::new(words.to_owned()).size(ControlSize::Sm).variant(Variant::look(Emphasis::Soft, tone(look)))
    }

    /// The width small secondary text takes on one line.
    fn caption_width(ui: &egui::Ui, text: &str) -> f32 {
        Text::new(text.to_owned()).role(TypeRole::Caption).measure_in(ui, Proposal::Ideal).x
    }

    pub(super) fn links_body(app: &mut DesignApp, ui: &mut egui::Ui) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        // Linked stories (Place and Link).
        let stories = app.session.execute("story.links", &json!({})).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
        if !stories.is_empty() {
            Text::new(tr("Linked Stories")).role(TypeRole::BodyStrong).show(ui);
            for l in &stories {
                ui.horizontal(|ui| {
                    let label = tr("Story {story} ← story {parent}")
                        .replace("{story}", &l["story"].to_string())
                        .replace("{parent}", &l["parent"].to_string());
                    Text::new(label).show(ui);
                    if l["outOfDate"].as_bool().unwrap_or(false) {
                        Badge::new(tr("⚠ out of date")).variant(Variant::look(Emphasis::Soft, Tone::Warn)).show(ui);
                        if link_button(app, ui, ("linked_story", l["story"].as_u64().unwrap_or(0), "update"), "Update", None, true).clicked {
                            let _ = app.run("story.updateLink", json!({"story": l["story"]}));
                        }
                    }
                });
            }
            Divider::horizontal().show(ui);
        }
        let Some((rows, unavailable)) = link_rows(app, ui) else {
            return;
        };
        if unavailable && !rows.is_empty() {
            small(ui, None, &tr("Link status is unavailable."), Shade::Muted, None);
        }
        // The chosen row belongs to the document it was chosen in, and holds only while that document still lists it: a
        // row of another document, or one gone from this list, is no choice. A reverted document keeps its uid but not
        // its identity epoch, and its ids may name other links.
        let row_id = |r: &Value| r["asset"].as_u64().or_else(|| r["story"].as_u64());
        let sel_key = egui::Id::unique("links_panel_sel").with(app.session.active().map(|st| (st.uid, st.identity_epoch)));
        let mut chosen: Option<u64> = ui.data(|d| d.get_temp(sel_key)).filter(|aid| rows.iter().any(|r| row_id(r) == Some(*aid)));
        if chosen.is_none() {
            ui.data_mut(|d| d.remove::<u64>(sel_key));
        }
        let item_key = sel_key.with("placement");
        let mut item: Option<u64> = ui.data(|d| d.get_temp(item_key));
        if let Some(id) = item {
            // A relink can move the placement to a different source. Never fall back to
            // changing the old source when the selected placement was deleted.
            chosen = rows.iter().find_map(|r| {
                let asset = r["asset"].as_u64()?;
                r["uses"].as_array()?.iter().any(|u| u["id"].as_u64() == Some(id)).then_some(asset)
            });
            if chosen.is_none() {
                item = None;
                ui.data_mut(|d| {
                    d.remove::<u64>(sel_key);
                    d.remove::<u64>(item_key);
                });
            }
        }
        if rows.is_empty() {
            Text::new(tr("No placed graphics.")).shade(Shade::Muted).show(ui);
            return;
        }
        // The canvas selection leads the chosen row: when it changes to a placed graphic, that graphic's asset becomes the
        // chosen one. Between changes a click on a row still picks it.
        let seen_key = egui::Id::unique(("links_panel_seen", app.session.active().map(|st| st.uid)));
        let selected: Vec<u64> = app.session.active().map(|st| st.selection.items.iter().map(|item| item.0).collect()).unwrap_or_default();
        if ui.data(|d| d.get_temp::<Vec<u64>>(seen_key)).as_ref() != Some(&selected) {
            let followed = app
                .session
                .active()
                .and_then(|st| {
                    st.selection.items.iter().find_map(|item| match &st.doc.item(*item)?.content {
                        designcraft_doc::Content::Graphic(g) => Some(g.asset.0),
                        _ => None,
                    })
                })
                .filter(|aid| rows.iter().any(|r| row_id(r) == Some(*aid)));
            if followed.is_some() {
                chosen = followed;
                item = None;
            }
            ui.data_mut(|d| d.insert_temp(seen_key, selected));
        }
        // Status and Page · PPI are as wide as their widest entry (a chip sized to its words, a short readout) and Name
        // takes the rest, so a file name stays readable and every column fits the panel; long source paths are cut.
        let width = ui.available_width();
        let looks: Vec<(String, StatusTone)> = rows
            .iter()
            .map(|r| {
                let (words, look) = status_look(r["status"].as_str().unwrap_or(""));
                (tr(words), look)
            })
            .collect();
        let chips: Vec<egui::Vec2> = looks.iter().map(|(words, look)| status_badge(words, *look).measure_in(ui, Proposal::Ideal)).collect();
        let uses: Vec<(String, bool)> = rows.iter().map(|r| use_info(&lang, r)).collect();
        let storage_w = if rows.iter().any(|r| r["storage"].as_str().is_some_and(|s| !s.is_empty())) { STORAGE_W } else { 0.0 };
        // The headers are buttons, wide enough for their words, the face's padding and a direction arrow.
        let header_w =
            |words: &str| Button::new(format!("{words} \u{25BC}")).variant(Variant::GHOST).size(ControlSize::Sm).measure_in(ui, Proposal::Ideal).x;
        let status_w = chips.iter().map(|chip| storage_w + chip.x).fold(header_w(&tr("Status")), f32::max);
        let info_w = uses.iter().map(|(info, _)| caption_width(ui, info)).fold(header_w(&tr("Page · PPI")), f32::max);
        let name_width = (width - status_w - info_w - 2.0 * COLUMN_GAP).max(NAME_MIN);
        let status_x = name_width + COLUMN_GAP;
        let info_x = status_x + status_w + COLUMN_GAP;
        let info_room = (width - info_x).max(0.0);
        let uid = app.session.active().map(|st| st.uid);
        // The column headers sort the list: each is a button, so the keyboard reaches them, and the sorted one shows
        // its direction. Panel state only; the document's order is untouched.
        let sort_key = egui::Id::unique(("links_panel_sort", uid));
        let mut sort: Option<super::sort::Sort> = ui.data(|d| d.get_temp(sort_key)).flatten();
        let b = block(ui, HEADER_H);
        for (column, label, x, w) in [
            (super::sort::Column::Name, tr("Name"), 0.0, name_width),
            (super::sort::Column::Status, tr("Status"), status_x, status_w),
            (super::sort::Column::Page, tr("Page · PPI"), info_x, info_room),
        ] {
            let active = sort.filter(|s| s.column == column);
            let arrow = match active {
                Some(s) if s.descending => " \u{25BC}",
                Some(_) => " \u{25B2}",
                None => "",
            };
            let tip = tr(match column {
                super::sort::Column::Name => "Sort by name",
                super::sort::Column::Status => "Sort by status",
                super::sort::Column::Page => "Sort by page",
            });
            let clicked = Button::new(format!("{label}{arrow}"))
                .id(ui.make_persistent_id(("links_sort", uid, column as u8)))
                .variant(Variant::GHOST)
                .size(ControlSize::Sm)
                .selected(active.is_some())
                .tooltip(tip)
                .show_at(ui, sub(b, x, 0.0, w, HEADER_H))
                .clicked();
            if clicked {
                sort = super::sort::Sort::after_click(sort, column);
            }
        }
        ui.data_mut(|d| d.insert_temp(sort_key, sort));
        let order = super::sort::order(&rows, sort, |r| r["uses"].as_array()?.first()?["pageIndex"].as_u64().map(|p| p as usize));
        let band = Tokens::get(ui.ctx()).panel_darker;
        for (index, &at) in order.iter().enumerate() {
            let (r, (words, look), chip, (info, low)) = (&rows[at], &looks[at], &chips[at], &uses[at]);
            // Asset and story ids come from one counter: a row is chosen by either.
            let aid = r["asset"].as_u64().or_else(|| r["story"].as_u64()).unwrap_or(0);
            let name = r["name"].as_str().unwrap_or("");
            let storage = r["storage"].as_str().unwrap_or("");
            let path = r["path"].as_str().filter(|path| !path.is_empty());
            let thumb = if r["story"].is_null() { app.session.active().and_then(|st| proxy_thumb(ui.ctx(), st.uid, &st.doc, aid)) } else { None };
            let b = block(ui, if path.is_some() { 38.0 } else { THUMB });
            // Every second row sits on the darker rounded band the native striped grid gave it, the first one included.
            if index % 2 == 0 {
                ui.painter().rect_filled(b.expand2(vec2(3.0, 2.0)), 3.0, band);
            }
            let mut x = 0.0;
            if let Some(tex) = thumb {
                let glyph = Thumb(tex.id());
                Icon::new(IconSpec::glyph(&glyph)).show_at(ui, sub(b, 0.0, 0.0, THUMB, THUMB));
                x = THUMB + 6.0;
            }
            let id = ui.make_persistent_id(("links_row", uid, aid));
            let picked = Button::new(name.to_owned())
                .id(id)
                .variant(Variant::GHOST)
                .size(ControlSize::Sm)
                .selected(chosen == Some(aid) && item.is_none())
                .show_at(ui, sub(b, x, 0.0, name_width - x, 20.0))
                .clicked();
            let picked_path = path.is_some_and(|path| {
                Button::new(path.to_owned())
                    .id(id.with("path"))
                    .variant(Variant::GHOST)
                    .size(ControlSize::Sm)
                    .tooltip(path.to_owned())
                    .show_at(ui, sub(b, x, 20.0, name_width - x, 16.0))
                    .clicked()
            });
            if picked || picked_path {
                chosen = Some(aid);
                item = None;
            }
            let mut sx = status_x;
            if !storage.is_empty() {
                let linked = storage == "linked";
                let glyph = Storage(linked);
                let tip = tr(if linked { "Linked: the file stays outside the document" } else { "Embedded: the document holds the file" });
                Icon::new(IconSpec::glyph(&glyph)).label(tip).show_at(ui, sub(b, sx, 3.0, 14.0, 14.0));
                sx += STORAGE_W;
            }
            let mut badge = status_badge(words, *look);
            // Why a link isn't followed (a path on another computer, a device).
            if let Some(why) = r["refused"].as_str() {
                badge = badge.tooltip(why.to_owned());
            }
            // A compact chip as wide as its words, centred on the name's line.
            let chip_w = chip.x.min((status_x + status_w - sx).max(0.0));
            badge.show_at(ui, sub(b, sx, ((20.0 - chip.y) / 2.0).max(0.0), chip_w, chip.y));
            small(ui, Some(sub(b, info_x, 2.0, info_room, 16.0)), info, Shade::Muted, low.then_some(Tone::Warn));
            if let Some(placements) = r["uses"].as_array().filter(|v| v.len() > 1 && r["asset"].is_u64()) {
                for (n, usage) in placements.iter().enumerate() {
                    let Some(iid) = usage["id"].as_u64() else { continue };
                    let label = format!("↳ {name} {}", n + 1);
                    let b = block(ui, FIELD_H);
                    if Button::new(label)
                        .id(id.with(("placement", iid)))
                        .variant(Variant::GHOST)
                        .size(ControlSize::Sm)
                        .selected(item == Some(iid))
                        .show_at(ui, sub(b, THUMB, 0.0, (width - THUMB).max(0.0), FIELD_H))
                        .clicked()
                    {
                        chosen = Some(aid);
                        item = Some(iid);
                    }
                }
            }
            ui.add_space(4.0);
        }
        if let Some(iid) = item {
            ui.data_mut(|d| d.insert_temp(item_key, iid));
            let scope = tr("Relink and Go To affect this placement. Update and Embed affect the whole source.");
            Text::new(scope).role(TypeRole::Caption).show(ui);
        } else {
            ui.data_mut(|d| d.remove::<u64>(item_key));
        }
        if let Some(c) = chosen {
            ui.data_mut(|d| d.insert_temp(sel_key, c));
        }
        ui.add_space(6.0);
        if let Some(path) = rows
            .iter()
            .find(|r| r["asset"].as_u64().or_else(|| r["story"].as_u64()) == chosen)
            .and_then(|r| r["path"].as_str())
            .filter(|path| !path.is_empty())
        {
            // A selected link stays distinguishable even if two rows truncate to the same prefix: its whole path, wrapped
            // in the panel's width (measured there and shown at that width, so no room the flow around it leaves
            // unbounded lets it run past the panel's edge).
            let width = ui.available_width();
            let mut shown = Text::new(path.to_owned()).role(TypeRole::Caption).shade(Shade::Muted);
            let height = shown.measure_in(ui, Proposal::Width(width)).y;
            let at = block(ui, height);
            shown.show_at(ui, sub(at, 0.0, 0.0, width, height));
            ui.add_space(6.0);
        }
        link_actions(app, ui, &rows, chosen, item);
    }

    pub(super) fn info_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
        for line in info_lines(app) {
            Text::new(line).show(ui);
        }
        Text::new(render_line(app)).shade(Shade::Muted).show(ui);
    }
}

#[cfg(test)]
mod ui223_links_tests {
    use super::*;
    use designcraft_doc::{Asset, AssetData, AssetId, Content, Graphic, ItemId, Storage, StoryId, TextFileLink};
    use egui::{Event, Key, Modifiers, PointerButton};
    use egui_kittest::{Harness, kittest::Queryable};
    use std::sync::Arc;

    const SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#4488cc"/></svg>"##;

    fn app() -> DesignApp {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"title": "Links actions"})).unwrap();
        app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(None));
        app
    }

    /// Relative sources in an unsaved document are refused before filesystem access. The SVG
    /// bytes and all document content are in memory; none of these fixtures writes a file.
    fn graphics() -> (DesignApp, Vec<ItemId>, Vec<AssetId>) {
        let mut app = app();
        let mut items = Vec::new();
        let mut assets = Vec::new();
        for (index, path) in [Some("studio-a/photo.svg"), Some("studio-b/photo.svg"), None].into_iter().enumerate() {
            let x = 72 + index * 100;
            let item = ItemId(app.run("frame.create", json!({"rect": [x, 72, x + 72, 144]})).unwrap()["id"].as_u64().unwrap());
            let doc = Arc::make_mut(&mut app.session.doc_mut().unwrap().doc);
            let asset = AssetId(doc.alloc());
            doc.assets.insert(
                asset,
                Arc::new(Asset {
                    id: asset,
                    name: if path.is_some() { "photo.svg" } else { "embedded.svg" }.into(),
                    mime: "image/svg+xml".into(),
                    link: path.map(str::to_owned),
                    storage: if path.is_some() { Storage::Linked } else { Storage::Embedded },
                    data: AssetData::embedded(SVG.to_vec()),
                    pixels: Some((32, 32)),
                    ..Default::default()
                }),
            );
            doc.item_mut(item).unwrap().content = Content::Graphic(Graphic {
                transparency: Default::default(),
                layer_options: None,
                asset,
                size: (72.0, 72.0),
                xf: designcraft_geom::Affine::IDENTITY,
                clip: None,
                auto_fit: Default::default(),
                fit_align: 4,
                crop: [0.0; 4],
                wrap: Default::default(),
                fill: Default::default(),
                color: None,
            });
            items.push(item);
            assets.push(asset);
        }
        (app, items, assets)
    }

    fn linked_stories() -> (DesignApp, StoryId, StoryId, StoryId) {
        let mut app = app();
        let parent = StoryId(
            app.run("frame.create", json!({"rect": [72, 72, 200, 140], "content": "text", "text": "Original"})).unwrap()["story"].as_u64().unwrap(),
        );
        let a = StoryId(app.run("story.placeAndLink", json!({"story": parent.0, "rect": [72, 160, 200, 230]})).unwrap()["story"].as_u64().unwrap());
        let b = StoryId(app.run("story.placeAndLink", json!({"story": parent.0, "rect": [72, 250, 200, 320]})).unwrap()["story"].as_u64().unwrap());
        app.run("story.setText", json!({"story": parent.0, "text": "Revised"})).unwrap();
        (app, parent, a, b)
    }

    fn region() -> egui::Id {
        egui::Id::NULL.with("ui223_links_test_region")
    }

    /// A real Arabic face is an explicit fixture precondition, not a synthetic glyph map. The licensed face comes first:
    /// the craft-fonts Arabic face the build pins (the face the app itself draws Arabic interface text with), so the
    /// test reads the same glyphs on every runner whatever fonts its OS has. A build without craft-fonts falls back to
    /// the OS's own Arabic face. Either way it keeps the app's current definitions and adds the face with the app's
    /// FontDb and baseline-aware fallback API.
    fn install_arabic_fixture(ctx: &egui::Context, language: &str) {
        #[cfg(target_os = "macos")]
        let system = "Geeza Pro";
        #[cfg(target_os = "windows")]
        let system = "Segoe UI";
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let system = "DejaVu Sans";
        let db = designcraft_fonts::FontDb::global();
        let craft = designcraft_fonts::CRAFT_FONTS.iter().find(|f| f.scripts.contains(&"Arab") && f.style == "Regular");
        let family = match craft {
            Some(font) => {
                db.add_font(font.bytes.to_vec());
                font.family
            }
            None => system,
        };
        assert!(
            db.has_family(family),
            "the Arabic fixture needs the craft-fonts Arabic face (CRAFT_FONTS_DIR) or the installed {system}; do not skip Arabic or substitute tofu"
        );
        let face = db.face(family, "Regular");
        assert!(face.family.eq_ignore_ascii_case(family), "the named fixture must resolve to {family}, not {}", face.family);
        assert!(!face.is_placeholder() && face.covers('\u{0627}'), "the Arabic face must contain a real alef glyph");
        for key in [
            "Name",
            "Status",
            "Page · PPI",
            "Choose a link.",
            "Relink…",
            "Go To",
            "Update",
            "Unlink",
            "Embed",
            "Unembed…",
            "Relink to Folder…",
            "Embedded",
            "⚠ Missing",
            "OK",
            "unused",
            "No placed graphics.",
            "Copy the file into the document",
            "Keep the graphic in a file and link to it",
        ] {
            for c in crate::i18n::tr(language, key).chars().filter(|c| designcraft_fonts::is_rtl(*c) && c.is_alphabetic()) {
                assert!(face.covers(c), "{family} lacks the real glyph U+{:04X} from {key}", u32::from(c));
            }
        }
        let mut definitions = ctx.fonts(|fonts| fonts.definitions().clone());
        let fallback = crate::theme::SystemFont::new("Arab", face.family.clone(), face.data().to_vec(), face.index());
        crate::theme::add_system_fallbacks(&mut definitions, &[fallback], language);
        ctx.set_fonts(definitions);
        eprintln!(
            "Arabic fixture: real existing {} {}, face {}, {} font bytes, explicit Links alphabetic-glyph coverage checked",
            face.family,
            face.style,
            face.index(),
            face.data().len()
        );
    }

    /// Real production panel, runtime hooks and input hook, but no desktop window or native chooser.
    fn harness(mut app: DesignApp) -> Harness<'static, DesignApp> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut locale_fonts_ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(500.0, 700.0)).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                if !locale_fonts_ready {
                    locale_fonts_ready = true;
                    if app.ui.language == "ar" {
                        install_arabic_fixture(ui.ctx(), &app.ui.language);
                        return;
                    }
                }
                let _ = craft_ui_widgets::runtime::inspect::record(ui, region(), |ui| links_panel(app, ui));
                crate::dialogs::show(app, ui.ctx());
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

    fn idle(h: &mut Harness<'_, DesignApp>, frames: usize) {
        for _ in 0..frames {
            frame(h, None);
        }
    }

    fn click_at(h: &mut Harness<'_, DesignApp>, rect: egui::Rect) {
        let pos = rect.center();
        frame(h, Some(Event::PointerMoved(pos)));
        for pressed in [true, false] {
            frame(h, Some(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }));
        }
        idle(h, 3);
    }

    fn click(h: &mut Harness<'_, DesignApp>, label: &str) {
        let rect = h.get_by_label(label).rect();
        click_at(h, rect);
    }

    fn key(h: &mut Harness<'_, DesignApp>, key: Key) {
        for pressed in [true, false] {
            frame(h, Some(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }));
        }
        idle(h, 3);
    }

    fn button(h: &Harness<'_, DesignApp>, label: &str) -> craft_ui_widgets::runtime::inspect::Element {
        let record = craft_ui_widgets::runtime::inspect::recorded(&h.ctx, region()).unwrap();
        record.elements.iter().find(|e| e.component == "Button" && e.facts.as_ref().and_then(|f| f.name.as_deref()) == Some(label)).unwrap().clone()
    }

    fn undo(app: &DesignApp) -> usize {
        app.session.active().unwrap().history.undo.len()
    }
    fn text(app: &DesignApp, story: StoryId) -> String {
        app.session.active().unwrap().doc.story(story).unwrap().text.clone()
    }
    fn command_count(app: &DesignApp, command: &str) -> usize {
        app.session.journal.iter().filter(|(id, _)| id == command).count()
    }

    fn assert_last_command(app: &DesignApp, command: &str, payload: Value) {
        assert_eq!(app.session.journal.last(), Some(&(command.to_owned(), payload)));
    }

    #[test]
    fn ui223_links_empty_list_drops_the_selected_link_before_undo_restores_it() {
        let (app, items, assets) = graphics();
        let mut h = harness(app);
        click(&mut h, "studio-b/photo.svg");
        assert!(!button(&h, "Go To").facts.as_ref().unwrap().disabled);

        let deleted = h.state_mut().run("edit.clear", json!({"ids": items})).unwrap();
        assert_eq!(deleted["deleted"], 3);
        idle(&mut h, 3);
        assert!(h.query_by_label("No placed graphics.").is_some());
        h.state_mut().run("edit.undo", json!({})).unwrap();
        idle(&mut h, 3);
        assert!(h.query_by_role_and_label(egui::accesskit::Role::Button, "studio-b/photo.svg").is_some(), "the same link has returned");
        assert!(h.query_by_label("Choose a link.").is_some(), "the empty list retired the old selection");
        assert!(h.query_by_label("Go To").is_none(), "restoring the links does not select one");

        click(&mut h, "studio-b/photo.svg");
        let go = button(&h, "Go To");
        click_at(&mut h, go.rect);
        assert_last_command(h.state(), "links.goTo", json!({"asset": assets[1].0}));
    }

    #[test]
    fn ui223_links_pointer_go_to_preserves_same_named_asset_identity() {
        let (app, items, assets) = graphics();
        let mut h = harness(app);
        click(&mut h, "studio-b/photo.svg");
        let steps = undo(h.state());
        let count = command_count(h.state(), "links.goTo");
        let go = button(&h, "Go To");
        assert!(!go.facts.as_ref().unwrap().disabled);
        click_at(&mut h, go.rect);
        assert_last_command(h.state(), "links.goTo", json!({"asset": assets[1].0}));
        assert_eq!(h.state().session.active().unwrap().selection.items, vec![items[1]]);
        assert_eq!(command_count(h.state(), "links.goTo"), count + 1);
        assert_eq!(undo(h.state()), steps, "navigation is not a document edit");
        let journal = h.state().session.journal.clone();
        idle(&mut h, 5);
        assert_eq!(h.state().session.journal, journal, "idle never replays the click");
        click(&mut h, "studio-a/photo.svg");
        click(&mut h, "Go To");
        assert_eq!(h.state().session.active().unwrap().selection.items, vec![items[0]]);
    }

    fn shared_graphics() -> (DesignApp, Vec<ItemId>, AssetId) {
        let (mut app, items, assets) = graphics();
        let doc = Arc::make_mut(&mut app.session.doc_mut().unwrap().doc);
        let first = doc.item(items[0]).unwrap().content.clone();
        doc.item_mut(items[2]).unwrap().content = first;
        (app, items, assets[0])
    }

    #[test]
    fn links_placement_and_source_buttons_have_distinct_targets() {
        let (app, items, aid) = shared_graphics();
        let mut h = harness(app);
        click(&mut h, "↳ photo.svg 2");
        assert!(h.query_by_label("Update").is_some());
        assert!(h.query_by_label("Embed").is_some());
        click(&mut h, "Go To");
        assert_last_command(h.state(), "links.goTo", json!({"item": items[2].0}));
        assert_eq!(h.state().session.active().unwrap().selection.items, vec![items[2]]);
        click(&mut h, "studio-a/photo.svg");
        click(&mut h, "Go To");
        assert_last_command(h.state(), "links.goTo", json!({"asset": aid.0}));
        assert_eq!(h.state().session.active().unwrap().selection.items.len(), 2);
    }

    #[test]
    fn ui223_links_chosen_row_follows_the_canvas_selection() {
        let (app, items, assets) = graphics();
        let mut h = harness(app);
        click(&mut h, "studio-a/photo.svg");
        h.state_mut().session.active_mut().unwrap().selection.items = vec![items[1]];
        idle(&mut h, 3);
        click(&mut h, "Go To");
        assert_last_command(h.state(), "links.goTo", json!({"asset": assets[1].0}));
    }

    #[test]
    fn ui223_links_missing_graphic_update_and_embed_are_inert() {
        let (app, _, _) = graphics();
        let mut h = harness(app);
        click(&mut h, "studio-b/photo.svg");
        let before = Arc::clone(&h.state().session.active().unwrap().doc);
        let journal = h.state().session.journal.clone();
        let steps = undo(h.state());
        for label in ["Update", "Embed"] {
            let disabled = button(&h, label);
            assert!(disabled.facts.as_ref().unwrap().disabled, "{label}");
            click_at(&mut h, disabled.rect);
        }
        idle(&mut h, 5);
        assert!(Arc::ptr_eq(&h.state().session.active().unwrap().doc, &before));
        assert_eq!(undo(h.state()), steps);
        assert_eq!(h.state().session.journal, journal);
    }

    #[test]
    fn ui223_links_pointer_story_update_targets_one_child_and_undo_restores_it() {
        let (app, parent, a, b) = linked_stories();
        let frames = app.session.active().unwrap().doc.story(b).unwrap().frames.clone();
        let mut h = harness(app);
        let label = format!("Story {} ← story {}", b.0, parent.0);
        let y = h.get_by_label(&label).rect().center().y;
        let rect = h.get_all_by_label("Update").find(|n| n.rect().y_range().contains(y)).unwrap().rect();
        let steps = undo(h.state());
        let count = command_count(h.state(), "story.updateLink");
        click_at(&mut h, rect);
        assert_last_command(h.state(), "story.updateLink", json!({"story": b.0}));
        assert_eq!(text(h.state(), b), "Revised");
        assert_eq!(text(h.state(), a), "Original");
        assert_eq!(h.state().session.active().unwrap().doc.story(b).unwrap().frames, frames);
        assert_eq!(undo(h.state()), steps + 1);
        idle(&mut h, 5);
        assert_eq!(command_count(h.state(), "story.updateLink"), count + 1);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(text(h.state(), b), "Original");
        assert_eq!(text(h.state(), a), "Original");
        assert_eq!(h.state().session.active().unwrap().doc.story(b).unwrap().frames, frames);
    }

    #[test]
    fn ui223_links_natural_tab_and_enter_update_story_once() {
        let (mut app, _, a, b) = linked_stories();
        // Only one out-of-date child, so the natural Tab target is unambiguous.
        app.run("story.updateLink", json!({"story": b.0})).unwrap();
        let mut h = harness(app);
        let update = button(&h, "Update");
        for _ in 0..8 {
            key(&mut h, Key::Tab);
            if h.ctx.memory(|m| m.focused()) == Some(update.id) {
                break;
            }
        }
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(update.id), "Tab must naturally reach the real SDK Button");
        assert_eq!(text(h.state(), a), "Original", "Tab does not activate");
        let count = command_count(h.state(), "story.updateLink");
        let steps = undo(h.state());
        key(&mut h, Key::Enter);
        assert_eq!(text(h.state(), a), "Revised");
        assert_last_command(h.state(), "story.updateLink", json!({"story": a.0}));
        assert_eq!(undo(h.state()), steps + 1);
        idle(&mut h, 5);
        assert_eq!(command_count(h.state(), "story.updateLink"), count + 1);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(text(h.state(), a), "Original");
    }

    #[test]
    fn ui223_links_file_story_unlink_uses_story_payload_and_one_undo() {
        let mut app = app();
        let mut stories = Vec::new();
        for (index, path) in ["studio-a/chapter.txt", "studio-b/chapter.txt"].into_iter().enumerate() {
            let story = StoryId(
                app.run("frame.create", json!({"rect": [72, 72 + 100 * index, 300, 140 + 100 * index], "content": "text", "text": "Layout edits"}))
                    .unwrap()["story"]
                    .as_u64()
                    .unwrap(),
            );
            Arc::make_mut(&mut app.session.doc_mut().unwrap().doc).story_mut(story).unwrap().file_link =
                Some(TextFileLink { path: path.into(), ..Default::default() });
            stories.push(story);
        }
        let mut h = harness(app);
        click(&mut h, "studio-b/chapter.txt");
        assert!(!button(&h, "Update").facts.as_ref().unwrap().disabled, "text can always be imported again");
        let before_update = undo(h.state());
        click(&mut h, "Update");
        assert_last_command(h.state(), "links.update", json!({"story": stories[1].0}));
        assert_eq!(undo(h.state()), before_update, "a missing source is not a document edit");
        assert_eq!(text(h.state(), stories[1]), "Layout edits");
        assert!(h.state().ui.dialog.is_none(), "a missing source does not replace edited text");
        let steps = undo(h.state());
        let count = command_count(h.state(), "links.embed");
        click(&mut h, "Unlink");
        assert_last_command(h.state(), "links.embed", json!({"story": stories[1].0}));
        let doc = &h.state().session.active().unwrap().doc;
        assert!(doc.story(stories[0]).unwrap().file_link.is_some());
        assert!(doc.story(stories[1]).unwrap().file_link.is_none());
        assert_eq!(text(h.state(), stories[1]), "Layout edits");
        assert_eq!(undo(h.state()), steps + 1);
        idle(&mut h, 5);
        assert_eq!(command_count(h.state(), "links.embed"), count + 1);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().session.active().unwrap().doc.story(stories[1]).unwrap().file_link.as_ref().unwrap().path, "studio-b/chapter.txt");
    }

    #[test]
    fn ui223_links_cancelled_relink_folder_and_unembed_leave_document_unchanged() {
        let (app, _, assets) = graphics();
        let mut h = harness(app);
        click(&mut h, "embedded.svg");
        for label in ["Relink…", "Relink to Folder…", "Unembed…"] {
            let before = Arc::clone(&h.state().session.active().unwrap().doc);
            let journal = h.state().session.journal.clone();
            let status = h.state().ui.status.clone();
            let steps = undo(h.state());
            click(&mut h, label);
            assert_eq!(h.state().file_dialogs.queued(), 1, "{label} asks, not writes");
            let asked_status = h.state().ui.status.clone();
            if label == "Unembed…" {
                // Existing app.run reports the failed original-file attempt before asking for
                // a folder. Cancel must not erase that truthful message or report a success.
                assert!(asked_status.contains("its original file is missing or has changed"), "{asked_status}");
            } else {
                assert_eq!(asked_status, status);
            }
            h.state_mut().settle_dialogs();
            idle(&mut h, 5);
            assert!(Arc::ptr_eq(&h.state().session.active().unwrap().doc, &before), "{label}");
            assert_eq!(undo(h.state()), steps, "{label}");
            assert_eq!(h.state().session.journal, journal, "cancel runs no continuation: {label}");
            assert_eq!(h.state().ui.status, asked_status);
            assert_eq!(h.state().session.active().unwrap().doc.assets[&assets[2]].storage, Storage::Embedded);
        }
    }

    #[test]
    fn ui223_links_cancel_edited_story_question_preserves_text_and_history() {
        let mut app = app();
        let story = StoryId(
            app.run("frame.create", json!({"rect": [72, 72, 300, 140], "content": "text", "text": "Layout edits"})).unwrap()["story"]
                .as_u64()
                .unwrap(),
        );
        // Seed the existing question as an in-memory fixture; positive file-change detection is
        // not claimed here, since that requires real source files. Render and cancel the real dialog.
        app.ui.dialog = Some(crate::dialogs::Dialog::new("updateLink", json!({"target": {"story": story.0}, "files": "chapter.txt"})));
        let mut h = harness(app);
        let journal = h.state().session.journal.clone();
        let steps = undo(h.state());
        key(&mut h, Key::Escape);
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(text(h.state(), story), "Layout edits");
        assert_eq!(undo(h.state()), steps);
        idle(&mut h, 5);
        assert_eq!(h.state().session.journal, journal);
    }

    #[test]
    fn ui223_links_localized_actions_keep_asset_identity() {
        for language in ["fr", "ar"] {
            let (mut app, items, assets) = graphics();
            app.ui.language = language.into();
            let label = crate::i18n::tr(language, "Go To").to_owned();
            let mut h = harness(app);
            click(&mut h, "studio-b/photo.svg");
            let go = button(&h, &label);
            click_at(&mut h, go.rect);
            assert_last_command(h.state(), "links.goTo", json!({"asset": assets[1].0}));
            assert_eq!(h.state().session.active().unwrap().selection.items, vec![items[1]]);
        }
    }

    /// The y of the row named `label`.
    fn row_y(h: &Harness<'_, DesignApp>, label: &str) -> f32 {
        h.get_by_label(label).rect().center().y
    }

    #[test]
    fn ui_links_headers_sort_the_list_and_leave_the_document_alone() {
        let (app, _, _) = graphics();
        let mut h = harness(app);
        let before = Arc::clone(&h.state().session.active().unwrap().doc);
        let steps = undo(h.state());
        let (a, b, e) = ("studio-a/photo.svg", "studio-b/photo.svg", "embedded.svg");
        assert!(row_y(&h, a) < row_y(&h, b) && row_y(&h, b) < row_y(&h, e), "the document's order to begin with");

        click(&mut h, "Name");
        assert!(row_y(&h, e) < row_y(&h, a) && row_y(&h, a) < row_y(&h, b), "by name, ascending");
        click(&mut h, "Name \u{25B2}");
        assert!(row_y(&h, b) < row_y(&h, a) && row_y(&h, a) < row_y(&h, e), "by name, descending");
        click(&mut h, "Name \u{25BC}");
        assert!(row_y(&h, a) < row_y(&h, b) && row_y(&h, b) < row_y(&h, e), "a third click returns to the document's order");

        // The chosen row stays chosen across a sort.
        click(&mut h, b);
        click(&mut h, "Status");
        assert!(!button(&h, "Go To").facts.as_ref().unwrap().disabled);
        click(&mut h, "Go To");
        assert_eq!(h.state().session.active().unwrap().selection.items.len(), 1);

        assert!(Arc::ptr_eq(&h.state().session.active().unwrap().doc, &before), "sorting is panel state, not an edit");
        assert_eq!(undo(h.state()), steps);
    }

    #[test]
    fn ui_links_sort_headers_are_reached_and_pressed_by_keyboard() {
        let (app, _, _) = graphics();
        let mut h = harness(app);
        let name = button(&h, "Name");
        for _ in 0..4 {
            key(&mut h, Key::Tab);
            if h.ctx.memory(|m| m.focused()) == Some(name.id) {
                break;
            }
        }
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(name.id), "Tab reaches the Name header");
        key(&mut h, Key::Enter);
        assert!(row_y(&h, "embedded.svg") < row_y(&h, "studio-a/photo.svg"));
    }

    #[test]
    fn ui_links_update_all_reloads_every_modified_link_in_one_undo_step() {
        let dir = std::env::temp_dir().join(format!("dc-links-update-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = app();
        let mut stories = Vec::new();
        for (index, name) in ["one.txt", "two.txt"].into_iter().enumerate() {
            let path = dir.join(name);
            std::fs::write(&path, "Before").unwrap();
            let y = 72 + 100 * index;
            let placed = app.run("file.place", json!({"path": path.to_string_lossy(), "link": true, "rect": [72, y, 300, y + 80]})).unwrap();
            stories.push(StoryId(placed["story"].as_u64().unwrap()));
        }
        let text = |app: &DesignApp, s: StoryId| app.session.active().unwrap().doc.story(s).unwrap().text.clone();
        let mut h = harness(app);
        let wait = |h: &mut Harness<'_, DesignApp>, enabled: bool| {
            for _ in 0..400 {
                idle(h, 1);
                if button(h, "Update All").facts.as_ref().unwrap().disabled != enabled {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("Update All never became {}", if enabled { "enabled" } else { "disabled" });
        };
        for name in ["one.txt", "two.txt"] {
            std::fs::write(dir.join(name), "After the render").unwrap();
        }
        // The file check polls; wake it as the window coming back to the front does.
        h.state_mut().links_worker.note_focus(egui::ViewportId::ROOT, false);
        wait(&mut h, true);

        let steps = undo(h.state());
        click(&mut h, "Update All");
        assert_last_command(h.state(), "links.update", json!({}));
        assert!(stories.iter().all(|s| text(h.state(), *s) == "After the render"));
        assert_eq!(undo(h.state()), steps + 1, "every link updated in one step");
        wait(&mut h, false);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert!(stories.iter().all(|s| text(h.state(), *s) == "Before"), "one undo restores them all");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
