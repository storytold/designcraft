//! Paragraph Styles, Character Styles and Object Styles panels.

use crate::DesignApp;

pub fn paragraph(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::list(app, ui, true);
}

pub fn character(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::list(app, ui, false);
}

/// The Paragraph, Character and Object Styles panels: rows, menus, commands and Undo steps, drawn with the framework's
/// components. Each pass collects what the user asked for and runs it after the components are shown.
mod framework {
    use craft_ui_panels::sections::Section;
    use craft_ui_widgets::buttons::{Button, IconButton};
    use craft_ui_widgets::contract::{Bind, PopupKind, Props as _, Show as _, ShowContainer as _, Sizing, Trigger};
    use craft_ui_widgets::display::{Divider, Picture, Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::list::ThumbAspect;
    use craft_ui_widgets::menu::{Menu, MenuItem};
    use craft_ui_widgets::primitives::{HAlign, IconSpec};
    use craft_ui_widgets::style::{TypeRole, Variant};
    use craft_ui_widgets::text::TextField;
    use serde_json::{Value, json};

    use super::{object_style_of_selection, selection_overrides_styles};

    /// The look of the row of the current style: a tinted accent fill, which reads as the selected row.
    const CURRENT: Variant = Variant::look(craft_theme::variant::Emphasis::Soft, craft_theme::variant::Tone::Accent);
    use crate::DesignApp;
    use crate::theme::Tokens;

    /// What a pass of a panel asks for.
    enum Act {
        /// A command.
        Run(&'static str, Value),
        /// The options dialog of a text style (paragraph when true).
        Options(bool, String),
        /// The options dialog of an object style.
        ObjectOptions(String),
        /// The New Object Style dialog.
        ObjectNew,
        /// A dialog that asks before deleting the named style.
        Delete(&'static str, String),
    }

    fn finish(app: &mut DesignApp, acts: Vec<Act>) {
        for act in acts {
            match act {
                Act::Run(id, params) => {
                    let _ = app.run(id, params);
                }
                Act::Options(para, name) => {
                    crate::dialogs::open_style_options(app, para, &name);
                }
                Act::ObjectOptions(name) => {
                    let _ = crate::object_style_dialog::open_edit(app, &name);
                }
                Act::ObjectNew => {
                    crate::object_style_dialog::open_new(app);
                }
                Act::Delete(dialog, name) => {
                    app.ui.dialog = Some(crate::dialogs::delete_style_dialog(app, dialog, json!({"name": name})));
                }
            }
        }
    }

    /// A row of a style menu; whether it ran.
    fn item(ui: &mut egui::Ui, salt: &str, label: String, enabled: bool) -> bool {
        MenuItem::new(label).id_salt(salt.to_owned()).enabled(enabled).show(ui).ran
    }

    /// A button at a panel's foot with the app's glyph; one that opens a menu says so.
    fn glyph_button(
        ui: &mut egui::Ui,
        salt: &str,
        glyph: &'static str,
        label: &str,
        enabled: bool,
        menu: bool,
    ) -> craft_ui_widgets::buttons::ButtonOutput {
        let button = IconButton::new(IconSpec::svg(crate::icons::id(glyph)))
            .id_salt(salt.to_owned())
            .label(label.to_owned())
            .tooltip(label.to_owned())
            .enabled(enabled);
        if menu { button.popup(PopupKind::Menu).show(ui) } else { button.show(ui) }
    }

    pub(super) fn list(app: &mut DesignApp, ui: &mut egui::Ui, para: bool) {
        let Some(st) = app.session.active() else { return };
        let identity = (st.uid, st.identity_epoch);
        let names: Vec<String> = if para {
            st.doc.styles.paragraph.iter().map(|s| s.name.clone()).collect()
        } else {
            st.doc.styles.character.iter().map(|s| s.name.clone()).collect()
        };
        // Each style's shortcut as menus show it and as a screen reader names it, by style name.
        let platform = app.keymap.platform();
        let held: Vec<(&String, &String)> = if para {
            st.doc.styles.paragraph.iter().map(|s| (&s.name, &s.shortcut)).collect()
        } else {
            st.doc.styles.character.iter().map(|s| (&s.name, &s.shortcut)).collect()
        };
        let shortcuts: std::collections::HashMap<String, (String, String)> = held
            .into_iter()
            .filter(|(_, sc)| !sc.is_empty())
            .map(|(n, sc)| {
                let texts = craft_keymap::Chord::parse(sc).map_or_else(|_| (sc.clone(), sc.clone()), |c| (c.display(platform), c.spoken(platform)));
                (n.clone(), texts)
            })
            .collect();
        let attrs = crate::panels::text_attrs(app);
        let current = attrs.as_ref().and_then(|a| a[if para { "paragraphStyle" } else { "characterStyle" }].as_str().map(str::to_string));
        let overrides = attrs
            .as_ref()
            .map(|a| {
                if para {
                    a["charOverrides"].as_u64().unwrap_or(0) + a["paraOverrides"].as_u64().unwrap_or(0)
                } else {
                    a["characterStyleOverrides"].as_u64().unwrap_or(0)
                }
            })
            .unwrap_or(0);
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
        let summary = match &current {
            Some(c) => format!("{}{}", crate::i18n::style_name(&lang, c), if overrides > 0 { "+" } else { "" }),
            None => tr("No text selected"),
        };
        // Groups (`Group/Name`) as folders, ungrouped styles first.
        let groups: Vec<String> = {
            let mut g: Vec<String> = names.iter().filter_map(|n| n.rsplit_once('/').map(|(g, _)| g.to_string())).collect();
            g.sort();
            g.dedup();
            g
        };
        let mut acts: Vec<Act> = Vec::new();
        let (mut create, mut trash) = (false, None::<String>);
        ui.push_id(("framework-styles", para, identity), |ui| {
            // Without text selected, clicking a row picks it in the panel so Delete can target unused styles.
            let picked_id = ui.make_persistent_id("picked");
            let mut picked =
                if current.is_some() { None } else { ui.data(|d| d.get_temp::<String>(picked_id)).filter(|n| names.iter().any(|x| x == n)) };
            Stack::new().id_salt("styles").fill_width().show(ui, |ui, _| {
                Text::new(summary.clone()).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                for n in names.iter().filter(|n| !n.contains('/')) {
                    if para && n == designcraft_doc::NO_PARA_STYLE {
                        continue;
                    }
                    text_row(&lang, ui, para, (n.as_str(), shortcuts.get(n)), (current.as_deref(), overrides > 0, &mut picked), &groups, &mut acts);
                }
                for g in &groups {
                    Section::new(g.clone()).id_salt(("style_group", para, g)).show(ui, |ui, _| {
                        for n in names.iter().filter(|n| n.rsplit_once('/').is_some_and(|(x, _)| x == g)) {
                            text_row(
                                &lang,
                                ui,
                                para,
                                (n.as_str(), shortcuts.get(n)),
                                (current.as_deref(), overrides > 0, &mut picked),
                                &groups,
                                &mut acts,
                            );
                        }
                    });
                }
                let deletable =
                    current.as_deref().or(picked.as_deref()).filter(|n| !n.starts_with('[') && names.iter().any(|x| x == n)).map(str::to_owned);
                Row::new().id_salt("styles_footer").fill_width().show(ui, |ui, _| {
                    let hint = if cfg!(target_os = "macos") { "⌥-click clears overrides" } else { "Alt-click clears overrides" };
                    Text::new(tr(hint)).role(TypeRole::Caption).shade(Shade::Faint).sizing(Sizing::FillWidth).show(ui);
                    let (load, command) = if para {
                        ("Load Paragraph Styles…", "app.loadParagraphStyles")
                    } else {
                        ("Load Character Styles…", "app.loadCharacterStyles")
                    };
                    let opener = glyph_button(ui, "styles_menu_opener", "menu", &tr("Load Styles"), true, true);
                    let _ =
                        Menu::new(tr("Load Styles")).id_salt(("styles_menu", para)).opened_by(&opener.response, Trigger::Click).show(ui, |ui, _| {
                            for (label, id) in [(load, command), ("Load All Text Styles…", "app.loadTextStyles")] {
                                if item(ui, id, tr(label), true) {
                                    acts.push(Act::Run(id, json!({})));
                                }
                            }
                        });
                    create |= create_button(app_label(&lang), ui, para, identity);
                    if glyph_button(ui, "styles_delete", "trash", &tr("Delete Style"), deletable.is_some(), false).clicked() {
                        trash = deletable.clone();
                    }
                });
            });
            ui.data_mut(|d| match picked {
                Some(n) => {
                    d.insert_temp(picked_id, n);
                }
                None => d.remove::<String>(picked_id),
            });
        });
        if let Some(n) = trash {
            let dialog = if para { "deleteParagraphStyle" } else { "deleteCharacterStyle" };
            acts.push(Act::Delete(dialog, n));
        }
        if create {
            let cmd = if para { "style.paragraph.create" } else { "style.character.create" };
            let base = if para { "Paragraph Style 1" } else { "Character Style 1" };
            acts.push(Act::Run(cmd, json!({"name": base, "fromSelection": true})));
        }
        finish(app, acts);
    }

    fn app_label(lang: &str) -> String {
        crate::i18n::tr(lang, crate::i18n::tr(lang, "Create New Style from Selection")).to_string()
    }

    /// The compact create action; its label is also its accessible name.
    fn create_button(label: String, ui: &mut egui::Ui, para: bool, identity: (u64, u64)) -> bool {
        Button::new(label.clone())
            .id_salt(("text-style-create", para, Some(identity)))
            .painted("+")
            .variant(Variant::GHOST)
            .tooltip(label)
            .show(ui)
            .clicked()
    }

    /// One text style: a click applies it (⌥ clears overrides) or picks it when no text is selected, a double click
    /// edits it, and the context menu holds edit, apply, redefine, break link, move to group and delete. Its shortcut,
    /// as (shown, spoken), is dimmed at the row's end, as a menu row shows one.
    fn text_row(
        lang: &str,
        ui: &mut egui::Ui,
        para: bool,
        (n, shortcut): (&str, Option<&(String, String)>),
        (current, overridden, picked): (Option<&str>, bool, &mut Option<String>),
        groups: &[String],
        acts: &mut Vec<Act>,
    ) {
        let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
        let shown = n.rsplit('/').next().unwrap_or(n);
        let label = if n.contains('/') { shown } else { crate::i18n::style_name(lang, shown) };
        let is_current = current == Some(n);
        let is_selected = is_current || picked.as_deref() == Some(n);
        let row_label = format!("{label}{}", if is_current && overridden { "+" } else { "" });
        let editable = n != if para { designcraft_doc::NO_PARA_STYLE } else { designcraft_doc::NO_CHAR_STYLE };
        let apply = if para { "style.paragraph.apply" } else { "style.character.apply" };
        let kind = if para { "paragraph" } else { "character" };
        let button = || {
            let b = Button::new(row_label.clone())
                .id_salt(("style_row", para, n.to_owned()))
                .variant(if is_selected { CURRENT } else { Variant::GHOST })
                .selected(is_selected)
                .align(HAlign::Start)
                .sizing(Sizing::FillWidth);
            match shortcut {
                Some((_, spoken)) => b.description(format!("{} {spoken}", tr("Shortcut"))),
                None => b,
            }
        };
        let out = match shortcut {
            Some((shown, _)) => {
                let line = Row::new().id_salt(("style_row_line", para, n.to_owned())).fill_width().show(ui, |ui, _| {
                    let out = button().show(ui);
                    Text::new(shown.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                    out
                });
                match line.inner {
                    Some(out) => out,
                    None => return,
                }
            }
            None => button().show(ui),
        };
        if out.clicks >= 2 && editable {
            acts.push(Act::Options(para, n.to_owned()));
        } else if out.clicked() {
            if current.is_some() {
                acts.push(Act::Run(apply, json!({"name": n, "clearOverrides": out.mods.alt})));
            } else if picked.as_deref() != Some(n) {
                *picked = Some(n.to_owned());
                ui.ctx().request_repaint();
            }
        }
        let _ = Menu::context(row_label, &out.response).id_salt(("style_menu", para, n.to_owned())).show(ui, |ui, _| {
            if editable && item(ui, "edit", tr("Edit \"{name}\"…").replace("{name}", label), true) {
                acts.push(Act::Options(para, n.to_owned()));
            }
            if item(ui, "apply", format!("{} \"{}\"", tr("Apply"), label), true) {
                acts.push(Act::Run(apply, json!({"name": n})));
            }
            if editable && is_current && item(ui, "redefine", tr("Redefine Style"), true) {
                let command = if para { "style.paragraph.redefine" } else { "style.character.redefine" };
                acts.push(Act::Run(command, json!({"name": n})));
            }
            if item(ui, "clear", tr("Apply \"{name}\", Clear Overrides").replace("{name}", label), true) {
                acts.push(Act::Run(apply, json!({"name": n, "clearOverrides": true})));
            }
            if is_current && item(ui, "break", tr("Break Link to Style"), true) {
                acts.push(Act::Run("style.breakLink", json!({"kind": kind})));
            }
            if !n.starts_with('[') {
                let _ = Menu::submenu_row(ui, tr("Move to Group"), |ui, _| {
                    if n.contains('/') && item(ui, "no_group", tr("[No Group]"), true) {
                        acts.push(Act::Run("style.group", json!({"kind": kind, "names": [n], "group": ""})));
                    }
                    for g in groups {
                        if n.rsplit_once('/').map(|(x, _)| x) != Some(g.as_str()) && item(ui, &format!("group:{g}"), g.clone(), true) {
                            acts.push(Act::Run("style.group", json!({"kind": kind, "names": [n], "group": g})));
                        }
                    }
                    Divider::horizontal().show(ui);
                    let id = ui.make_persistent_id(("new_style_group", para));
                    let mut name: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
                    let hint = tr("New group…");
                    let out = TextField::new(hint.clone(), Bind::bound(&mut name))
                        .id_salt(("new_style_group", para))
                        .placeholder(hint)
                        .limit(None)
                        .submits()
                        .show(ui);
                    if out.events.committed().is_some() && !name.trim().is_empty() {
                        acts.push(Act::Run("style.group", json!({"kind": kind, "names": [n], "group": name.trim()})));
                        name.clear();
                    }
                    ui.data_mut(|d| d.insert_temp(id, name));
                });
                Divider::horizontal().show(ui);
                let (dialog, label) =
                    if para { ("deleteParagraphStyle", "Delete Paragraph Style…") } else { ("deleteCharacterStyle", "Delete Character Style…") };
                if item(ui, "delete", tr(label), true) {
                    acts.push(Act::Delete(dialog, n.to_owned()));
                }
            }
        });
    }

    pub(super) fn object(app: &mut DesignApp, ui: &mut egui::Ui) {
        let t = Tokens::get(ui.ctx());
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
        let Some(st) = app.session.active() else { return };
        let identity = (st.uid, st.identity_epoch);
        let names: Vec<String> = st.doc.styles.object.iter().map(|s| s.name.clone()).collect();
        let (default_graphic, default_text) = (st.doc.styles.default_graphic_frame.clone(), st.doc.styles.default_text_frame.clone());
        let current = object_style_of_selection(app);
        let selected = current.is_some();
        let over = selection_overrides_styles(app);
        let shown = |n: &str, over: bool| format!("{}{}", crate::i18n::style_name(&lang, n), if over { "+" } else { "" });
        let summary = current.as_ref().map_or_else(String::new, |(n, over)| shown(n, *over));
        let icon = t.icon;
        let mut acts: Vec<Act> = Vec::new();
        let (mut create, mut clear, mut trash) = (None, false, None::<String>);
        // The style Delete and Duplicate act on: the selection's, unless it is a built-in one.
        let deletable = current.as_ref().map(|(n, _)| n.clone()).filter(|n| !designcraft_doc::is_builtin_object_style(n));
        ui.push_id(("framework-object-styles", identity), |ui| {
            Stack::new().id_salt("object_styles").fill_width().show(ui, |ui, _| {
                if !summary.is_empty() {
                    Text::new(summary.clone()).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                }
                for n in &names {
                    let is_current = current.as_ref().is_some_and(|(c, _)| c == n);
                    let label = shown(n, is_current && current.as_ref().is_some_and(|c| c.1));
                    let editable = n != designcraft_doc::NO_OBJECT_STYLE;
                    let (graphic, text) = (*n == default_graphic, *n == default_text);
                    Row::new().id_salt(("object_style_row", n.clone())).fill_width().show(ui, |ui, _| {
                        let out = Button::new(label.clone())
                            .id_salt(("object_style", n.clone()))
                            .variant(if is_current { CURRENT } else { Variant::GHOST })
                            .align(HAlign::Start)
                            .sizing(Sizing::FillWidth)
                            .show(ui);
                        // The default styles of new graphic and text frames, as InDesign marks them.
                        Picture::painter("", ThumbAspect::SQUARE, move |cx, rect| {
                            if graphic || text {
                                let mark = egui::Rect::from_center_size(rect.center(), egui::vec2(11.0, 11.0));
                                cx.painter.rect_stroke(mark, 0.0, egui::Stroke::new(1.0, icon), egui::StrokeKind::Inside);
                                if text {
                                    cx.painter.text(mark.center(), egui::Align2::CENTER_CENTER, "T", egui::FontId::proportional(8.5), icon);
                                }
                            }
                        })
                        .id_salt(("object_style_mark", n.clone()))
                        .show(ui);
                        if out.clicks >= 2 && editable {
                            acts.push(Act::ObjectOptions(n.clone()));
                        } else if out.clicked() && selected {
                            acts.push(Act::Run("style.object.apply", json!({"name": n})));
                        }
                        let name = crate::i18n::style_name(&lang, n);
                        let _ = Menu::context(label.clone(), &out.response).id_salt(("object_style_menu", n.clone())).show(ui, |ui, _| {
                            if editable && item(ui, "edit", tr("Edit \"{name}\"…").replace("{name}", name), true) {
                                acts.push(Act::ObjectOptions(n.clone()));
                            }
                            if item(ui, "apply", format!("{} \"{}\"", tr("Apply"), name), selected) {
                                acts.push(Act::Run("style.object.apply", json!({"name": n})));
                            }
                            if item(ui, "duplicate", tr("Duplicate Style"), editable) {
                                acts.push(Act::Run("style.object.duplicate", json!({"name": n})));
                            }
                            if item(ui, "delete", tr("Delete Style…"), !designcraft_doc::is_builtin_object_style(n)) {
                                acts.push(Act::Delete("deleteObjectStyle", n.clone()));
                            }
                        });
                    });
                }
                Row::new().id_salt("object_styles_footer").fill_width().show(ui, |ui, _| {
                    let opener = glyph_button(ui, "object_styles_menu_opener", "menu", &tr("Object Styles"), true, true);
                    let _ =
                        Menu::new(tr("Object Styles")).id_salt("object_styles_menu").opened_by(&opener.response, Trigger::Click).show(ui, |ui, _| {
                            if item(ui, "new", tr("New Object Style…"), true) {
                                acts.push(Act::ObjectNew);
                            }
                            if let Some((n, _)) = current.as_ref().filter(|(n, _)| n != designcraft_doc::NO_OBJECT_STYLE)
                                && item(ui, "options", tr("Object Style Options…"), true)
                            {
                                acts.push(Act::ObjectOptions(n.clone()));
                            }
                            if let Some((n, _)) = current.as_ref().filter(|(n, _)| n != designcraft_doc::NO_OBJECT_STYLE)
                                && item(ui, "duplicate_current", tr("Duplicate Style"), true)
                            {
                                acts.push(Act::Run("style.object.duplicate", json!({"name": n})));
                            }
                            if item(ui, "delete_current", tr("Delete Style…"), deletable.is_some())
                                && let Some(n) = &deletable
                            {
                                acts.push(Act::Delete("deleteObjectStyle", n.clone()));
                            }
                        });
                    clear |= glyph_button(ui, "object_styles_clear", "style-clear", &tr("Clear Overrides"), over, false).clicked() && over;
                    let new = glyph_button(ui, "object_styles_new", "style-new", &tr("Create New Style"), true, false);
                    if new.clicked() {
                        create = Some(new.mods.alt);
                    }
                    if glyph_button(ui, "object_styles_delete", "trash", &tr("Delete Style"), deletable.is_some(), false).clicked() {
                        trash = deletable.clone();
                    }
                });
            });
        });
        if let Some(n) = trash {
            acts.push(Act::Delete("deleteObjectStyle", n));
        }
        if clear {
            acts.push(Act::Run("style.object.clearOverrides", json!({})));
        }
        // Alt-click, or nothing selected: the New Object Style dialog; otherwise the selection's style is captured.
        match create {
            Some(alt) if alt || !selected => acts.push(Act::ObjectNew),
            Some(_) => acts.push(Act::Run("style.object.create", json!({"name": "Object Style 1", "fromSelection": true}))),
            None => {}
        }
        finish(app, acts);
    }
}

/// The selected object's style, and whether the object differs from it (an override: `+`): its
/// own attributes, or a text frame's paragraphs in other styles than the object style gives them.
fn object_style_of_selection(app: &DesignApp) -> Option<(String, bool)> {
    let st = app.session.active()?;
    let it = st.selection.items.first().and_then(|i| st.doc.item(*i))?;
    Some((it.object_style.clone(), overrides_its_style(&st.doc, it)))
}

/// Whether `it` differs from its object style: its own attributes, or a text frame's paragraphs
/// in other styles than the object style gives them.
fn overrides_its_style(doc: &designcraft_doc::Document, it: &designcraft_doc::Item) -> bool {
    let Some(os) = doc.styles.object_style(&it.object_style) else { return false };
    let mut styled = it.clone();
    os.apply_to(&mut styled);
    styled != *it || it.text_frame().is_some_and(|tf| doc.story(tf.story).is_some_and(|s| !os.story_follows(&doc.styles, s)))
}

/// Whether any selected object differs from its object style (Clear Overrides clears them all).
pub(crate) fn selection_overrides_styles(app: &DesignApp) -> bool {
    app.session.active().is_some_and(|st| st.selection.items.iter().filter_map(|i| st.doc.item(*i)).any(|it| overrides_its_style(&st.doc, it)))
}

/// Window › Styles › Object Styles, as InDesign's: the selected object's style on top (`+` when
/// it is overridden), the document's object styles (a click applies one to the selection, a
/// double-click opens its options; the default graphic and text frame styles are marked), and at
/// the bottom Clear Overrides and Create New Style (⌥/Alt-click: the New Object Style dialog).
pub fn object(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::object(app, ui);
}

#[cfg(test)]
mod tests {
    use egui::vec2;
    use egui_kittest::kittest::NodeT as _;
    use egui_kittest::{Harness, kittest::Queryable};
    use serde_json::json;

    use super::*;

    /// A text frame whose paragraphs left its object style's paragraph style shows the override
    /// mark, and Clear Overrides puts them back.
    #[test]
    fn a_paragraph_style_change_is_an_object_style_override() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", serde_json::json!({})).unwrap();
        app.run("style.paragraph.create", serde_json::json!({"name": "Caption"})).unwrap();
        app.run("style.object.create", serde_json::json!({"name": "Captioned", "fromSelection": false, "paragraphStyle": "Caption"})).unwrap();
        let f = app.run("frame.create", serde_json::json!({"rect": [36, 36, 300, 200], "content": "text", "text": "One"})).unwrap();
        app.run("style.object.apply", serde_json::json!({"name": "Captioned", "ids": [f["id"]]})).unwrap();
        app.run("selection.set", serde_json::json!({"ids": [f["id"]]})).unwrap();
        assert_eq!(object_style_of_selection(&app), Some(("Captioned".into(), false)));
        app.run("text.select", serde_json::json!({"story": f["story"], "anchor": 0, "focus": 3})).unwrap();
        app.run("style.paragraph.apply", serde_json::json!({"name": designcraft_doc::BASIC_PARAGRAPH})).unwrap();
        app.run("selection.set", serde_json::json!({"ids": [f["id"]]})).unwrap();
        assert_eq!(object_style_of_selection(&app), Some(("Captioned".into(), true)), "the + mark");
        app.run("style.object.clearOverrides", serde_json::json!({})).unwrap();
        assert_eq!(object_style_of_selection(&app), Some(("Captioned".into(), false)));
    }

    #[test]
    fn selected_style_context_menu_redefines_its_format() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let frame = app.run("frame.create", json!({"rect":[36,36,300,200],"content":"text","text":"Headline"})).unwrap();
        app.run("text.select", json!({"story":frame["story"],"anchor":0,"focus":8})).unwrap();
        app.run("style.paragraph.create", json!({"name":"Header","chars":{"size":18}})).unwrap();
        app.run("style.paragraph.apply", json!({"name":"Header"})).unwrap();
        app.run("type.char", json!({"size":24})).unwrap();
        let mut h = text_style_harness(app, true, true);
        let at = h.get_by_role_and_label(egui::accesskit::Role::Button, "Header+").rect().center();
        text_style_event(&mut h, egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            text_style_event(
                &mut h,
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() },
            );
            text_style_steps(&mut h, 2);
        }
        let at = h.get_by_label("Redefine Style").rect().center();
        text_style_event(&mut h, egui::Event::PointerMoved(at));
        text_style_pointer(&mut h, at, true);
        text_style_pointer(&mut h, at, false);
        text_style_steps(&mut h, 3);
        assert_eq!(h.state().session.doc().unwrap().doc.styles.para("Header").unwrap().chars.size, Some(24.0));
    }

    /// The Object Styles panel: the selected frame's style is marked (`+` once overridden), a
    /// click applies a style, the eraser clears the overrides, + makes a style from the selection.
    #[test]
    fn object_styles_panel_applies_marks_overrides_and_creates() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let id = app.run("frame.create", json!({"rect": [36, 36, 136, 136], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
        app.run("selection.set", json!({"ids": [id]})).unwrap();
        app.run("style.object.create", json!({"name": "Framed", "fromSelection": false, "stroke": {"swatch": "[Paper]", "weight": 3}})).unwrap();
        let mut h = panel_harness(app, vec2(320.0, 260.0), true, object);
        text_style_steps(&mut h, 4);
        text_style_click(&mut h, "Framed");
        text_style_steps(&mut h, 3);
        // The style on top and its row.
        assert_eq!(h.get_all_by_label("Framed").count(), 2);
        let style = |h: &Harness<DesignApp>| h.state().session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().clone();
        assert_eq!((style(&h).object_style.as_str(), style(&h).stroke.weight), ("Framed", 3.0));
        h.state_mut().run("object.stroke", json!({"weight": 1})).unwrap();
        text_style_steps(&mut h, 3);
        assert_eq!(h.get_all_by_label("Framed+").count(), 2);
        text_style_click(&mut h, "Clear Overrides");
        text_style_steps(&mut h, 3);
        assert_eq!(style(&h).stroke.weight, 3.0);
        assert_eq!(h.get_all_by_label("Framed").count(), 2);
        text_style_click(&mut h, "Create New Style");
        text_style_steps(&mut h, 3);
        let styles = h.state().session.active().unwrap().doc.styles.object.iter().map(|o| o.name.clone()).collect::<Vec<_>>();
        assert!(styles.contains(&"Object Style 1".to_string()), "{styles:?}");
    }

    /// The trash button opens Delete Object Style for the selected frame's style; confirming with a
    /// replacement removes the style and moves the frame to the replacement.
    #[test]
    fn object_styles_panel_deletes_the_selected_style_with_a_replacement() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let id = app.run("frame.create", json!({"rect": [36, 36, 136, 136], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
        app.run("selection.set", json!({"ids": [id]})).unwrap();
        app.run("style.object.create", json!({"name": "Framed", "fromSelection": false, "stroke": {"swatch": "[Paper]", "weight": 3}})).unwrap();
        app.run("style.object.create", json!({"name": "Plain", "fromSelection": false})).unwrap();
        app.run("style.object.apply", json!({"name": "Framed"})).unwrap();
        let mut h = panel_harness(app, vec2(320.0, 300.0), true, object);
        text_style_steps(&mut h, 4);
        text_style_click(&mut h, "Delete Style");
        text_style_steps(&mut h, 3);
        let dialog = h.state().ui.dialog.as_ref().expect("the delete dialog opens");
        assert_eq!((dialog.id.as_str(), dialog.s("name")), ("deleteObjectStyle", "Framed".to_string()));
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("replaceWith".into(), json!("Plain"));
        crate::dialogs::confirm(h.state_mut()).unwrap();
        text_style_steps(&mut h, 3);
        let app = h.state();
        let doc = &app.session.active().unwrap().doc;
        assert!(doc.styles.object_style("Framed").is_none());
        assert_eq!(doc.item(designcraft_doc::ItemId(id)).unwrap().object_style, "Plain");
    }

    /// A Delete Object Style dialog opened on one document does nothing once another is active.
    #[test]
    fn delete_object_style_dialog_refuses_after_the_document_changed() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("style.object.create", json!({"name": "Framed", "fromSelection": false})).unwrap();
        let first = app.session.active().unwrap().uid;
        app.ui.dialog = Some(crate::dialogs::delete_style_dialog(&app, "deleteObjectStyle", json!({"name": "Framed"})));
        app.run("file.new", json!({})).unwrap();
        app.run("style.object.create", json!({"name": "Framed", "fromSelection": false})).unwrap();
        assert_ne!(app.session.active().unwrap().uid, first);
        assert!(crate::dialogs::confirm(&mut app).is_err());
        assert!(app.session.active().unwrap().doc.styles.object_style("Framed").is_some());
        let open = app.ui.dialog.as_ref().expect("the refused dialog stays open");
        assert!(!open.s("status").is_empty(), "the refusal is shown");

        // Opened through the control channel, the dialog binds the active document and confirms.
        app.ui.dialog = None;
        let ctx = egui::Context::default();
        let (req, _) = crate::control::ControlRequest::new("ui.dialog.open", json!({"id": "deleteObjectStyle", "fields": {"name": "Framed"}}));
        crate::control::handle(&mut app, &ctx, &req);
        crate::dialogs::confirm(&mut app).unwrap();
        assert!(app.session.active().unwrap().doc.styles.object_style("Framed").is_none());
    }

    /// Clear Overrides is on when any selected frame differs from its style, not only the first;
    /// the label on top describes the first.
    #[test]
    fn clear_overrides_is_on_when_a_later_selected_frame_is_overridden() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let frame = |app: &mut DesignApp, x: f64| {
            app.run("frame.create", json!({"rect": [x, 36, x + 100.0, 136], "content": "graphic"})).unwrap()["id"].as_u64().unwrap()
        };
        let (a, b) = (frame(&mut app, 36.0), frame(&mut app, 200.0));
        app.run("style.object.create", json!({"name": "Framed", "fromSelection": false, "stroke": {"swatch": "[Paper]", "weight": 3}})).unwrap();
        app.run("style.object.apply", json!({"name": "Framed", "ids": [a, b]})).unwrap();
        app.run("object.stroke", json!({"weight": 1, "ids": [b]})).unwrap();
        app.run("selection.set", json!({"ids": [a, b]})).unwrap();
        let mut h = panel_harness(app, vec2(320.0, 260.0), true, object);
        text_style_steps(&mut h, 4);
        assert_eq!(h.get_all_by_label("Framed").count(), 2, "the first frame follows its style");
        text_style_click(&mut h, "Clear Overrides");
        text_style_steps(&mut h, 3);
        let weight = |h: &Harness<DesignApp>| h.state().session.active().unwrap().doc.item(designcraft_doc::ItemId(b)).unwrap().stroke.weight;
        assert_eq!(weight(&h), 3.0);
    }

    #[test]
    fn paragraph_color_override_is_marked_and_cleared_from_the_row_menu() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36,36,300,200], "content": "text", "text": "Header"})).unwrap();
        app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 6})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Header", "chars": {"fill": "[Black]"}})).unwrap();
        app.run("style.paragraph.apply", json!({"name": "Header"})).unwrap();
        app.run("style.character.create", json!({"name": "Emphasis", "chars": {"underline": true}})).unwrap();
        app.run("style.character.apply", json!({"name": "Emphasis"})).unwrap();
        app.run("type.char", json!({"fill": "[Paper]"})).unwrap();
        let mut h = panel_harness(app, vec2(460.0, 300.0), true, paragraph);
        text_style_steps(&mut h, 3);
        let at = h.get_by_role_and_label(egui::accesskit::Role::Button, "Header+").rect().center();
        text_style_event(&mut h, egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            text_style_event(
                &mut h,
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() },
            );
            text_style_steps(&mut h, 2);
        }
        text_style_click_item(&mut h, "Apply \"Header\", Clear Overrides");
        text_style_steps(&mut h, 3);
        let app = h.state_mut();
        let a = app.run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!(a["chars"]["fill"], "[Black]");
        assert_eq!(a["chars"]["underline"], true);
        assert_eq!(a["characterStyle"], "Emphasis");
        assert_eq!(a["charOverrides"], 0);
        assert_eq!(a["paraOverrides"], 0);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.run("type.selectionAttrs", json!({})).unwrap()["chars"]["fill"], "[Paper]");
    }

    #[test]
    fn named_character_styles_and_redundant_local_values_are_not_paragraph_overrides() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36,36,300,200], "content": "text", "text": "Body text"})).unwrap();
        app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 4})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Body", "para": {"spaceAfter": 6}, "chars": {"size": 10}})).unwrap();
        app.run("style.paragraph.apply", json!({"name": "Body"})).unwrap();
        app.run("style.character.create", json!({"name": "Italic", "chars": {"fontStyle": "Italic"}})).unwrap();
        app.run("style.character.apply", json!({"name": "Italic"})).unwrap();
        app.run("type.char", json!({"size": 10, "fontStyle": "Italic"})).unwrap();
        app.run("type.para", json!({"spaceAfter": 6})).unwrap();
        let a = app.run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!((a["paraOverrides"].as_u64(), a["charOverrides"].as_u64()), (Some(0), Some(0)));
        let mut h = panel_harness(app, vec2(360.0, 240.0), true, paragraph);
        text_style_steps(&mut h, 3);
        assert!(h.query_by_label("Body+").is_none());
        assert!(h.query_all_by_label("Body").next().is_some());
    }

    #[test]
    fn character_style_plus_captures_selection_for_reuse() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let frame = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "alpha beta"})).unwrap();
        app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 5})).unwrap();
        app.run("type.char", json!({"underline": true})).unwrap();
        let selection = app.session.doc().unwrap().selection.clone();
        let undo_len = app.session.doc().unwrap().history.undo.len();
        let mut h = panel_harness(app, vec2(360.0, 240.0), true, character);
        text_style_steps(&mut h, 3);
        text_style_click(&mut h, "Create New Style from Selection");
        text_style_steps(&mut h, 3);
        let app = h.state_mut();
        let style = app.session.doc().unwrap().doc.styles.char_style("Character Style 1").unwrap();
        assert_eq!(style.chars, designcraft_doc::CharAttrs { underline: Some(true), ..Default::default() });
        assert_eq!(app.session.doc().unwrap().selection, selection);
        assert_eq!(app.session.doc().unwrap().history.undo.len(), undo_len + 1);
        app.run("text.select", json!({"story": frame["story"], "anchor": 6, "focus": 10})).unwrap();
        app.run("style.character.apply", json!({"name": "Character Style 1"})).unwrap();
        assert_eq!(app.run("type.selectionAttrs", json!({})).unwrap()["chars"]["underline"], true);
    }

    #[test]
    fn character_style_override_is_marked_and_cleared_from_the_row_menu() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Italic text"})).unwrap();
        app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 6})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Body", "para": {"spaceAfter": 6}, "chars": {"size": 12}})).unwrap();
        app.run("style.paragraph.apply", json!({"name": "Body"})).unwrap();
        app.run("type.para", json!({"spaceAfter": 14})).unwrap();
        app.run("style.character.create", json!({"name": "Italic", "chars": {"fontStyle": "Italic"}})).unwrap();
        app.run("type.char", json!({"fontStyle": "Regular", "size": 18})).unwrap();
        app.run("style.character.apply", json!({"name": "Italic"})).unwrap();
        let mut h = panel_harness(app, vec2(460.0, 300.0), true, character);
        let at = h.get_by_role_and_label(egui::accesskit::Role::Button, "Italic+").rect().center();
        text_style_event(&mut h, egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            text_style_event(
                &mut h,
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() },
            );
            text_style_steps(&mut h, 2);
        }
        text_style_click_item(&mut h, "Apply \"Italic\", Clear Overrides");
        text_style_steps(&mut h, 3);
        assert!(h.query_by_label("Italic+").is_none());
        let app = h.state_mut();
        let a = app.run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!(a["characterStyle"], "Italic");
        assert_eq!(a["chars"]["fontStyle"], "Italic");
        assert_eq!(a["chars"]["size"], 12.0);
        assert_eq!(a["characterStyleOverrides"], 0);
        assert_eq!(a["charOverrides"], 0);
        assert_eq!(a["para"]["spaceAfter"], 14.0);
        app.run("edit.undo", json!({})).unwrap();
        let undone = app.run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!(undone["chars"]["fontStyle"], "Regular");
        assert_eq!(undone["chars"]["size"], 18.0);
    }

    #[test]
    fn character_style_click_and_alt_click_apply_and_clear_overrides() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Italic text"})).unwrap();
        app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 6})).unwrap();
        app.run("style.character.create", json!({"name": "Italic", "chars": {"fontStyle": "Italic"}})).unwrap();
        app.run("type.char", json!({"fontStyle": "Regular", "underline": true})).unwrap();
        let mut h = panel_harness(app, vec2(460.0, 300.0), true, character);
        text_style_click(&mut h, "Italic");
        let kept = h.state_mut().run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!(kept["characterStyle"], "Italic");
        assert_eq!(kept["chars"]["fontStyle"], "Regular");
        assert_eq!(kept["chars"]["underline"], true);
        let at = h.get_by_role_and_label(egui::accesskit::Role::Button, "Italic+").rect().center();
        text_style_event(&mut h, egui::Event::ModifiersChanged(egui::Modifiers::ALT));
        text_style_event(&mut h, egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            text_style_event(
                &mut h,
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::ALT },
            );
            text_style_steps(&mut h, 2);
        }
        text_style_steps(&mut h, 2);
        assert!(h.query_by_label("Italic+").is_none());
        let a = h.state_mut().run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!(a["characterStyle"], "Italic");
        assert_eq!(a["chars"]["fontStyle"], "Italic");
        assert_eq!(a["chars"]["underline"], false);
        assert_eq!(a["characterStyleOverrides"], 0);
        assert_eq!(a["charOverrides"], 0);
    }

    /// `panel` of a size drawn each pass in a context that has the framework's runtime installed.
    fn panel_harness(mut app: DesignApp, size: egui::Vec2, enabled: bool, panel: fn(&mut DesignApp, &mut egui::Ui)) -> Harness<'static, DesignApp> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(size).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), "");
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                ui.add_enabled_ui(enabled, |ui| panel(app, ui));
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        text_style_steps(&mut h, 3);
        h
    }

    fn text_style_harness(app: DesignApp, para: bool, enabled: bool) -> Harness<'static, DesignApp> {
        panel_harness(app, vec2(380.0, 520.0), enabled, if para { paragraph } else { character })
    }

    fn text_style_event(h: &mut Harness<'_, DesignApp>, event: egui::Event) {
        let mut raw = std::mem::take(h.input_mut());
        raw.events.push(event);
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }

    fn text_style_steps(h: &mut Harness<'_, DesignApp>, count: usize) {
        for _ in 0..count {
            let mut raw = std::mem::take(h.input_mut());
            let ctx = h.ctx.clone();
            h.state_mut().raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.step();
        }
    }

    fn text_style_pointer(h: &mut Harness<'_, DesignApp>, at: egui::Pos2, pressed: bool) {
        text_style_event(h, egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
    }

    fn text_style_click(h: &mut Harness<'_, DesignApp>, label: &str) {
        let at = h.get_by_role_and_label(egui::accesskit::Role::Button, label).rect().center();
        text_style_event(h, egui::Event::PointerMoved(at));
        text_style_pointer(h, at, true);
        text_style_pointer(h, at, false);
        text_style_steps(h, 3);
    }

    /// Clicks the menu row (or any control) named `label`.
    fn text_style_click_item(h: &mut Harness<'_, DesignApp>, label: &str) {
        let at = h.get_by_label(label).rect().center();
        text_style_event(h, egui::Event::PointerMoved(at));
        text_style_pointer(h, at, true);
        text_style_pointer(h, at, false);
        text_style_steps(h, 3);
    }

    fn text_style_space(h: &mut Harness<'_, DesignApp>) {
        for pressed in [true, false] {
            text_style_event(
                h,
                egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE },
            );
        }
        text_style_steps(h, 3);
    }

    fn text_style_commands(h: &Harness<'_, DesignApp>) -> Vec<(String, serde_json::Value)> {
        h.state().session.journal.iter().filter(|(id, _)| id.starts_with("style.")).cloned().collect()
    }

    fn text_style_undo_len(h: &Harness<'_, DesignApp>) -> usize {
        h.state().session.doc().unwrap().history.undo.len()
    }

    fn text_style_select(app: &mut DesignApp, story: designcraft_doc::StoryId, anchor: usize, focus: usize) {
        app.run("text.select", json!({"story": story.0, "anchor": anchor, "focus": focus})).unwrap();
    }

    fn text_style_fixture(para: bool) -> (DesignApp, designcraft_doc::StoryId, designcraft_doc::StoryId) {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({})).unwrap();
        let source = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "source\nunchanged"})).unwrap();
        let target = app.run("frame.create", json!({"rect": [36, 220, 300, 400], "content": "text", "text": "zero béta tail\nother"})).unwrap();
        let source = designcraft_doc::StoryId(source["story"].as_u64().unwrap());
        let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
        text_style_select(&mut app, source, 0, 6);
        if para {
            app.run("type.char", json!({"size": 23, "tracking": 42, "underline": true})).unwrap();
            app.run("type.para", json!({"align": "center", "spaceAfter": 9})).unwrap();
        } else {
            // A character style must capture local character attributes, not the paragraph's size/spacing.
            app.run("style.paragraph.create", json!({"name": "Source base", "chars": {"size": 29}, "para": {"spaceAfter": 17}})).unwrap();
            app.run("style.paragraph.apply", json!({"name": "Source base"})).unwrap();
            app.run("type.char", json!({"tracking": 37, "underline": true})).unwrap();
        }
        (app, source, target)
    }

    fn text_style_create_apply_journey(para: bool) {
        let (app, source, target) = text_style_fixture(para);
        let source_selection = app.session.doc().unwrap().selection.clone();
        let source_before = app.session.doc().unwrap().doc.story(source).unwrap().clone();
        let target_before = app.session.doc().unwrap().doc.story(target).unwrap().clone();
        let mut h = text_style_harness(app, para, true);
        let before = text_style_undo_len(&h);
        let create = if para { "style.paragraph.create" } else { "style.character.create" };
        let apply = if para { "style.paragraph.apply" } else { "style.character.apply" };
        let name = if para { "Paragraph Style 1" } else { "Character Style 1" };
        text_style_click(&mut h, "Create New Style from Selection");
        assert_eq!(text_style_commands(&h).last().unwrap(), &(create.into(), json!({"name": name, "fromSelection": true})));
        assert_eq!(text_style_undo_len(&h), before + 1);
        assert_eq!(h.state().session.doc().unwrap().selection, source_selection, "creation must not apply or retarget the selection");
        assert_eq!(h.state().session.doc().unwrap().doc.story(source).unwrap(), &source_before);
        assert_eq!(h.state().session.doc().unwrap().doc.story(target).unwrap(), &target_before);
        created_style_is_the_selections(&h, para, name);
        let commands = text_style_commands(&h);
        text_style_steps(&mut h, 3);
        assert_eq!(text_style_commands(&h), commands, "an idle pass must not replay creation");
        text_style_select(h.state_mut(), target, 5, "zero béta".len());
        let selection = h.state().session.doc().unwrap().selection.clone();
        let target_attrs = h.state_mut().run("type.selectionAttrs", json!({})).unwrap();
        text_style_steps(&mut h, 3);
        // This is the existing production style_row, not a replacement apply button or direct apply setter.
        text_style_click(&mut h, name);
        assert_eq!(text_style_commands(&h).last().unwrap(), &(apply.into(), json!({"name": name, "clearOverrides": false})));
        assert_eq!(text_style_undo_len(&h), before + 2, "create and apply are independent Undo steps");
        assert_eq!(h.state().session.doc().unwrap().selection, selection);
        applied_style_reaches_only_the_selection(&mut h, para, name, target, &target_before, &target_attrs);
        assert_eq!(h.state().session.doc().unwrap().doc.story(source).unwrap(), &source_before);
        two_undos_restore_target_and_styles(&mut h, para, name, target, &target_before, before);
        assert_eq!(h.state().session.doc().unwrap().selection, source_selection);
    }

    /// The style made from the selection captured the selection's own attributes, as its kind's style holds them.
    fn created_style_is_the_selections(h: &Harness<'_, DesignApp>, para: bool, name: &str) {
        if para {
            let style = h.state().session.doc().unwrap().doc.styles.para(name).unwrap();
            assert_eq!((style.chars.size, style.chars.tracking, style.chars.underline), (Some(23.0), Some(42.0), Some(true)));
            assert_eq!(style.para.space_after, Some(9.0));
        } else {
            let style = h.state().session.doc().unwrap().doc.styles.char_style(name).unwrap();
            assert_eq!(style.chars, designcraft_doc::CharAttrs { tracking: Some(37.0), underline: Some(true), ..Default::default() });
        }
    }

    /// The applied style reached `target` and only its own text run: the source paragraph formatting is left alone.
    fn applied_style_reaches_only_the_selection(
        h: &mut Harness<'_, DesignApp>,
        para: bool,
        name: &str,
        target: designcraft_doc::StoryId,
        target_before: &designcraft_doc::Story,
        target_attrs: &serde_json::Value,
    ) {
        let attrs = h.state_mut().run("type.selectionAttrs", json!({})).unwrap();
        let story = h.state().session.doc().unwrap().doc.story(target).unwrap();
        assert_eq!(story.text, target_before.text);
        if para {
            assert_eq!(story.paras[0].style, name);
            assert_eq!(story.paras[1], target_before.paras[1], "the other paragraph is unchanged");
            assert_eq!(attrs["paragraphStyle"], name);
            assert_eq!(attrs["chars"]["size"], 23.0);
            assert_eq!(attrs["chars"]["tracking"], 42.0);
            assert_eq!(attrs["para"]["spaceAfter"], 9.0);
            assert_eq!(attrs["para"]["align"], "center");
        } else {
            assert_eq!(story.paras, target_before.paras, "a character style must not freeze source paragraph formatting");
            assert_eq!(attrs["characterStyle"], name);
            assert_eq!(attrs["chars"]["size"], target_attrs["chars"]["size"], "size stays inherited from the target");
            assert_eq!(attrs["chars"]["tracking"], 37.0);
            assert_eq!(attrs["chars"]["underline"], true);
            for (pos, _) in story.text.char_indices() {
                assert_eq!(story.char_format_of(pos).style == name, (5.."zero béta".len()).contains(&pos), "exact byte {pos}");
            }
        }
    }

    /// The two Undo steps an apply and a creation made: the target's text formatting first, then the style itself.
    fn two_undos_restore_target_and_styles(
        h: &mut Harness<'_, DesignApp>,
        para: bool,
        name: &str,
        target: designcraft_doc::StoryId,
        target_before: &designcraft_doc::Story,
        before: usize,
    ) {
        h.state_mut().run("edit.undo", json!({})).unwrap();
        text_style_steps(h, 3);
        assert_eq!(h.state().session.doc().unwrap().doc.story(target).unwrap(), target_before);
        assert_eq!(text_style_undo_len(h), before + 1);
        let styles = &h.state().session.doc().unwrap().doc.styles;
        assert!(if para { styles.para(name).is_some() } else { styles.char_style(name).is_some() });
        h.state_mut().run("edit.undo", json!({})).unwrap();
        text_style_steps(h, 3);
        let styles = &h.state().session.doc().unwrap().doc.styles;
        assert!(if para { styles.para(name).is_none() } else { styles.char_style(name).is_none() });
        assert_eq!(text_style_undo_len(h), before);
    }

    #[test]
    fn sdk_paragraph_create_from_selection_applies_through_real_row_and_undo() {
        text_style_create_apply_journey(true);
    }

    #[test]
    fn sdk_character_create_from_selection_applies_through_real_row_and_undo() {
        text_style_create_apply_journey(false);
    }

    #[test]
    fn sdk_text_style_create_no_selection_unique_names_keyboard_and_no_replay() {
        for para in [true, false] {
            let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
            app.run("file.new", json!({})).unwrap();
            let mut h = text_style_harness(app, para, true);
            let before = text_style_undo_len(&h);
            let name = if para { "Paragraph Style 1" } else { "Character Style 1" };
            let command = if para { "style.paragraph.create" } else { "style.character.create" };
            assert!(!h.get_by_label("Create New Style from Selection").accesskit_node().is_disabled(), "no new no-selection gate");
            text_style_click(&mut h, "Create New Style from Selection");
            // SDK Button has a keyboard stop but no TAKE_FOCUS sense: its pointer click must not
            // be treated as keyboard focus. Reach the actual control with an ordinary Tab before
            // Space, keeping the same unique-name, command, Undo-count and no-replay assertions.
            assert!(
                !h.get_by_label("Create New Style from Selection").is_focused(),
                "the pointer click alone must not be mistaken for keyboard focus"
            );
            // The style rows are keyboard stops of their own now (they are framework buttons), so natural Tab
            // passes through them before it reaches the create control: press it until the control is focused.
            let create_focused =
                |h: &Harness<'_, DesignApp>| h.get_by_role_and_label(egui::accesskit::Role::Button, "Create New Style from Selection").is_focused();
            for _ in 0..24 {
                if create_focused(&h) {
                    break;
                }
                for pressed in [true, false] {
                    text_style_event(
                        &mut h,
                        egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE },
                    );
                }
                text_style_steps(&mut h, 3);
            }
            assert!(
                h.get_by_role_and_label(egui::accesskit::Role::Button, "Create New Style from Selection").is_focused(),
                "natural Tab reaches the create control before Space; focused widget: {:?}",
                h.ctx.memory(|m| m.focused())
            );
            text_style_space(&mut h);
            assert_eq!(text_style_undo_len(&h), before + 2);
            assert_eq!(
                text_style_commands(&h),
                vec![(command.into(), json!({"name": name, "fromSelection": true})), (command.into(), json!({"name": name, "fromSelection": true})),]
            );
            let styles = &h.state().session.doc().unwrap().doc.styles;
            if para {
                assert_eq!(styles.para(name).unwrap().chars, designcraft_doc::CharAttrs::default());
                assert!(styles.para(&format!("{name} 2")).is_some());
            } else {
                assert_eq!(styles.char_style(name).unwrap().chars, designcraft_doc::CharAttrs::default());
                assert!(styles.char_style(&format!("{name} 2")).is_some());
            }
            let commands = text_style_commands(&h);
            text_style_steps(&mut h, 3);
            assert_eq!(text_style_commands(&h), commands);
            assert_eq!(text_style_undo_len(&h), before + 2);
            for remaining in [before + 1, before] {
                h.state_mut().run("edit.undo", json!({})).unwrap();
                text_style_steps(&mut h, 3);
                assert_eq!(text_style_undo_len(&h), remaining);
            }
        }
    }

    #[test]
    fn sdk_text_style_create_captured_invalid_paragraph_is_refused_without_edit() {
        let (mut app, source, target) = text_style_fixture(true);
        // Synthetic imported-document fixture: unlike a UI edit, imported formatting can be invalid.
        // Only fixture setup writes it directly; the refusal is exercised through the real create control.
        let doc = std::sync::Arc::make_mut(&mut app.session.doc_mut().unwrap().doc);
        let story = std::sync::Arc::make_mut(doc.stories.get_mut(&source).unwrap());
        story.paras[0].para.left_indent = Some(-1.0);
        let original = app.session.doc().unwrap().doc.clone();
        let selection = app.session.doc().unwrap().selection.clone();
        let mut h = text_style_harness(app, true, true);
        let before = text_style_undo_len(&h);
        let commands = text_style_commands(&h);
        text_style_click(&mut h, "Create New Style from Selection");
        assert!(h.state().ui.status.contains("style.paragraph.create"));
        assert!(h.state().ui.status.contains("leftIndent"));
        assert_eq!(h.state().session.doc().unwrap().doc, original);
        assert_eq!(h.state().session.doc().unwrap().selection, selection);
        assert_eq!(h.state().session.doc().unwrap().doc.story(target).unwrap(), original.story(target).unwrap());
        assert_eq!(text_style_undo_len(&h), before);
        assert_eq!(text_style_commands(&h), commands, "a refusal is not journaled as a successful create");
    }

    #[test]
    fn sdk_text_style_create_compact_localized_disabled() {
        for para in [true, false] {
            for enabled in [true, false] {
                let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
                app.run("file.new", json!({})).unwrap();
                app.ui.language = "ja".into();
                let mut h = text_style_harness(app, para, enabled);
                let label = crate::i18n::tr("ja", "Create New Style from Selection");
                let control = h.get_by_role_and_label(egui::accesskit::Role::Button, label);
                let size = control.rect().size();
                assert!(
                    size.x > 0.0 && size.x <= 64.0 && size.y > 0.0 && size.y <= 48.0,
                    "the plus stays compact at the SDK default footprint: {size:?}"
                );
                assert!(control.rect().right() <= 380.0, "the action fits the actual panel parent");
                assert_eq!(control.accesskit_node().is_disabled(), !enabled);
                let before = text_style_undo_len(&h);
                text_style_click(&mut h, label);
                assert_eq!(text_style_undo_len(&h), before + usize::from(enabled));
                assert_eq!(text_style_commands(&h).len(), usize::from(enabled));
            }
        }
    }

    #[test]
    fn sdk_text_style_create_document_identity_rejects_old_pointer_release() {
        for para in [true, false] {
            let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
            app.run("file.new", json!({})).unwrap();
            app.run("file.new", json!({})).unwrap();
            app.run("file.activate", json!({"index": 0})).unwrap();
            let first = app.session.doc().unwrap().uid;
            let mut h = text_style_harness(app, para, true);
            let label = "Create New Style from Selection";
            let at = h.get_by_role_and_label(egui::accesskit::Role::Button, label).rect().center();
            text_style_event(&mut h, egui::Event::PointerMoved(at));
            text_style_pointer(&mut h, at, true);
            h.state_mut().run("file.activate", json!({"index": 1})).unwrap();
            text_style_steps(&mut h, 3);
            assert_ne!(h.state().session.doc().unwrap().uid, first);
            text_style_pointer(&mut h, at, false);
            text_style_steps(&mut h, 3);
            assert!(text_style_commands(&h).is_empty(), "a pressed control from another document cannot create here");
            assert_eq!(text_style_undo_len(&h), 0);
            text_style_click(&mut h, label);
            assert_eq!(text_style_commands(&h).len(), 1, "positive control on the current document");
            assert_eq!(text_style_undo_len(&h), 1);
            h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
            text_style_steps(&mut h, 3);
            assert_eq!(h.state().session.doc().unwrap().uid, first);
            assert_eq!(text_style_undo_len(&h), 0);
            let styles = &h.state().session.doc().unwrap().doc.styles;
            assert!(if para { styles.para("Paragraph Style 1").is_none() } else { styles.char_style("Character Style 1").is_none() });
        }
    }

    /// With no text selected, clicking an unused style picks it without error and enables the trash button;
    /// built-in styles stay non-deletable, and picks or open delete dialogs do not carry across documents.
    #[test]
    fn text_styles_panel_trash_deletes_unused_style_without_selection_and_guards_builtins() {
        for para in [true, false] {
            let (create_cmd, builtin, dialog_id) = if para {
                ("style.paragraph.create", designcraft_doc::BASIC_PARAGRAPH, "deleteParagraphStyle")
            } else {
                ("style.character.create", designcraft_doc::NO_CHAR_STYLE, "deleteCharacterStyle")
            };
            let has_style = |h: &Harness<'_, DesignApp>, name: &str| {
                let styles = &h.state().session.active().unwrap().doc.styles;
                if para { styles.para(name).is_some() } else { styles.char_style(name).is_some() }
            };
            let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({})).unwrap();
            app.run(create_cmd, json!({"name": "Unused"})).unwrap();
            app.run("file.new", json!({})).unwrap();
            app.run(create_cmd, json!({"name": "Unused"})).unwrap();
            app.run("file.activate", json!({"index": 0})).unwrap();
            let mut h = text_style_harness(app, para, true);

            let trash_disabled =
                |h: &Harness<'_, DesignApp>| h.get_by_role_and_label(egui::accesskit::Role::Button, "Delete Style").accesskit_node().is_disabled();
            let row_toggled =
                |h: &Harness<'_, DesignApp>, label: &str| h.get_by_role_and_label(egui::accesskit::Role::Button, label).accesskit_node().toggled();
            assert!(trash_disabled(&h), "disabled until a deletable style is picked");
            assert_eq!(row_toggled(&h, "Unused"), Some(egui::accesskit::Toggled::False));

            // Picking a built-in style does not apply or error and keeps Delete Style disabled.
            text_style_click(&mut h, builtin);
            assert_eq!(row_toggled(&h, builtin), Some(egui::accesskit::Toggled::True));
            assert_eq!(row_toggled(&h, "Unused"), Some(egui::accesskit::Toggled::False));
            assert!(trash_disabled(&h), "built-in styles cannot be deleted");
            assert!(h.state().ui.status.is_empty(), "clicking without text selected must not fail apply");

            // Picking a custom unused style enables Delete Style, but only for this document.
            text_style_click(&mut h, "Unused");
            assert_eq!(row_toggled(&h, "Unused"), Some(egui::accesskit::Toggled::True));
            assert_eq!(row_toggled(&h, builtin), Some(egui::accesskit::Toggled::False));
            assert!(!trash_disabled(&h));
            assert!(h.state().ui.status.is_empty());

            h.state_mut().run("file.activate", json!({"index": 1})).unwrap();
            text_style_steps(&mut h, 3);
            assert_eq!(row_toggled(&h, "Unused"), Some(egui::accesskit::Toggled::False), "a pick on doc 0 must not leak to doc 1");
            assert!(trash_disabled(&h), "a pick on doc 0 must not leak to doc 1");

            // Open the delete dialog on doc 0, switch to doc 1, and verify confirmation is refused.
            h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
            text_style_steps(&mut h, 3);
            text_style_click(&mut h, "Delete Style");
            let dialog = h.state().ui.dialog.as_ref().expect("the delete dialog opens");
            assert_eq!((dialog.id.as_str(), dialog.s("name")), (dialog_id, "Unused".to_string()));
            h.state_mut().run("file.activate", json!({"index": 1})).unwrap();
            let refused = crate::dialogs::confirm(h.state_mut()).unwrap_err();
            assert!(has_style(&h, "Unused"), "doc 1's style must remain intact");
            let open = h.state().ui.dialog.as_ref().expect("the refused dialog stays open");
            assert_eq!(open.s("status"), refused);
            assert!(open.announce_status, "the refusal is announced");
            assert_eq!(h.state().ui.status, refused);

            // Confirming on doc 0 deletes the unused style and disables the trash button again.
            h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
            crate::dialogs::confirm(h.state_mut()).unwrap();
            text_style_steps(&mut h, 3);
            assert!(!has_style(&h, "Unused"));
            assert!(trash_disabled(&h));
        }
    }

    /// With text selected, the trash button targets the selected text's custom style and reassigns text on confirm;
    /// without text selected, keyboard Tab and Space pick an unused style and open the delete dialog via the trash button.
    #[test]
    fn text_styles_panel_trash_deletes_selected_text_style_and_works_by_keyboard() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Title"})).unwrap();
        let story = designcraft_doc::StoryId(f["story"].as_u64().unwrap());
        app.run("style.paragraph.create", json!({"name": "Heading"})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Body"})).unwrap();
        text_style_select(&mut app, story, 0, 5);
        let mut h = text_style_harness(app, true, true);

        let trash_disabled =
            |h: &Harness<'_, DesignApp>| h.get_by_role_and_label(egui::accesskit::Role::Button, "Delete Style").accesskit_node().is_disabled();
        // Selected text starts in [Basic Paragraph], which cannot be deleted.
        assert!(trash_disabled(&h));

        // Applying Heading makes it the active style and enables Delete Style.
        text_style_click(&mut h, "Heading");
        assert!(!trash_disabled(&h));
        text_style_click(&mut h, "Delete Style");
        let dialog = h.state().ui.dialog.as_ref().expect("the delete dialog opens");
        assert_eq!((dialog.id.as_str(), dialog.s("name")), ("deleteParagraphStyle", "Heading".to_string()));
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("replaceWith".into(), json!("Body"));
        crate::dialogs::confirm(h.state_mut()).unwrap();
        text_style_steps(&mut h, 3);
        let doc = &h.state().session.active().unwrap().doc;
        assert!(doc.styles.para("Heading").is_none());
        assert_eq!(doc.story(story).unwrap().paras[0].style, "Body");

        // Clear selection and delete an unused style purely via Tab and Space.
        h.state_mut().run("edit.deselectAll", json!({})).unwrap();
        h.state_mut().run("style.paragraph.create", json!({"name": "Temp"})).unwrap();
        text_style_steps(&mut h, 3);
        assert!(trash_disabled(&h));

        let tab_to = |h: &mut Harness<'_, DesignApp>, label: &str| {
            for _ in 0..32 {
                if h.get_by_role_and_label(egui::accesskit::Role::Button, label).is_focused() {
                    return;
                }
                for pressed in [true, false] {
                    text_style_event(
                        h,
                        egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE },
                    );
                }
                text_style_steps(h, 2);
            }
            panic!("Tab did not reach `{label}`");
        };

        tab_to(&mut h, "Temp");
        text_style_space(&mut h);
        assert!(!trash_disabled(&h), "Space on the row picked Temp");
        tab_to(&mut h, "Delete Style");
        text_style_space(&mut h);
        let dialog = h.state().ui.dialog.as_ref().expect("Space on Delete Style opens the delete dialog");
        assert_eq!((dialog.id.as_str(), dialog.s("name")), ("deleteParagraphStyle", "Temp".to_string()));
    }
}
