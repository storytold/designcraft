//! Hyperlinks and Bookmarks panels (Window › Interactive).

use serde_json::{Value, json};

use crate::DesignApp;
use crate::app::file_dialogs::Bound;

/// A hyperlink's destination (`hyperlink.list`'s `dest`) as the panel shows it. A text anchor
/// shows its name and page from `anchors` (`anchor.list`), or that it is missing once its text is gone.
fn dest_text(lang: &str, d: &Value, anchors: &[Value]) -> String {
    use crate::i18n::tr;
    let v = &d["value"];
    match d["kind"].as_str() {
        Some("url") => v.as_str().unwrap_or("").to_string(),
        Some("email") => format!("mailto:{}", v.as_str().unwrap_or("")),
        Some("page") => format!("{} {}", tr(lang, "Page"), v.as_u64().unwrap_or(0) + 1),
        Some("anchor") => match anchors.iter().find(|a| a["id"] == *v) {
            Some(a) => {
                let name = a["name"].as_str().unwrap_or("");
                match a["page"].as_str() {
                    Some(page) => tr(lang, "Text anchor “{name}” on page {page}").replace("{name}", name).replace("{page}", page),
                    None => tr(lang, "Text anchor “{name}”").replace("{name}", name),
                }
            }
            None => tr(lang, "Missing text anchor: its text was deleted").to_string(),
        },
        _ => d.to_string(),
    }
}

/// The room under a panel's last line, so the body never ends flush against the edge of its window.
const PANEL_BOTTOM_INSET: f32 = 14.0;

/// Leaves [`PANEL_BOTTOM_INSET`] under what the panel drew; every panel of this file, `library` and `datamerge` ends
/// with it.
pub(crate) fn bottom_inset(ui: &mut egui::Ui) {
    ui.add_space(PANEL_BOTTOM_INSET);
}

/// Window › Interactive › Hyperlinks: a URL and New over the document's hyperlinks; a name goes to its source.
pub fn hyperlinks(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::hyperlinks(app, ui);
    bottom_inset(ui);
}

/// Window › Interactive › Bookmarks: the PDF outline; a name goes to its page.
pub fn bookmarks(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::bookmarks(app, ui);
    bottom_inset(ui);
}

/// Articles panel: reading-order lists for EPUB / HTML export.
pub fn articles(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::articles(app, ui);
    bottom_inset(ui);
}

/// Tags panel and structure: document and preset tags (click to tag the selection), the stored
/// structure with its Add Untagged Items, New Element and move actions, XML export/import.
pub fn tags(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::tags(app, ui);
    bottom_inset(ui);
}

/// Independent Tags/XML controls use actual parent/input-measurement readiness.
fn tags_editable(ui: &egui::Ui) -> bool {
    if ui.is_sizing_pass() {
        return false;
    }
    if craft_ui_widgets::runtime::measure::active(ui.ctx()) {
        return false;
    }
    ui.is_enabled()
}

#[derive(Clone, Default)]
struct TagsWorkflowDraft {
    document: Option<(u64, u64)>,
    name: String,
    problems: Option<Vec<String>>,
    /// The structure row selected in the panel.
    selected: Option<StructKey>,
    /// The control that takes key focus once it is drawn again (its id changes with the edit it made), and the
    /// passes it has been asked for.
    refocus: Option<(Refocus, u8)>,
}

/// A structure row's identity across edits: a structural element by its id, a story or item node by its frame, which
/// stays when the node is given an element id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum StructKey {
    Element(u64),
    Frame(u64),
}

/// What gets key focus back after a Tags action rebuilt the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refocus {
    Row(StructKey),
    Action(&'static str),
}

fn tags_identity(app: &DesignApp) -> Option<(u64, u64, u64)> {
    app.session.active().map(|st| (st.uid, st.identity_epoch, st.revision))
}

fn tags_targets(app: &DesignApp) -> String {
    app.session
        .active()
        .map(|st| {
            json!({
                "items": st.selection.items.iter().map(|id| id.0).collect::<Vec<_>>(),
                "text": st.selection.text.map(|t| json!({"story": t.story.0, "anchor": t.anchor, "focus": t.focus}))
            })
            .to_string()
        })
        .unwrap_or_default()
}

/// Hyperlinks, Bookmarks, Articles and Tags on the craft framework, drawn with framework components only. Ids are
/// scoped by the document state, so a press held over one document's control never lands on another's.
mod framework {
    use super::{Refocus, StructKey, TagsWorkflowDraft, ask_then_run, dest_text, tags_editable, tags_identity, tags_targets};
    use crate::DesignApp;
    use craft_behavior::{DisplayOrder, ItemSource, Selection};
    use craft_theme::ControlSize;
    use craft_theme::Srgba;
    use craft_ui_widgets::buttons::{Button, Link};
    use craft_ui_widgets::choice::Checkbox;
    use craft_ui_widgets::contract::{
        ActivateOn, Bind, CollectionEvent, LeadOnOpen, Politeness, Props as _, Scroll, SelectMode, Show as _, ShowCollection as _,
        ShowContainer as _, Sizing, SpaceAction, announce,
    };
    use craft_ui_widgets::display::{Divider, Icon, Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::list::{List, ListRow};
    use craft_ui_widgets::primitives::{HAlign, IconSpec};
    use craft_ui_widgets::runtime::focus::FocusRequest;
    use craft_ui_widgets::style::{TypeRole, Variant};
    use craft_ui_widgets::text::TextField;
    use serde_json::{Value, json};

    /// Commands a pass collected, run once it is drawn.
    type Commands = Vec<(&'static str, Value)>;

    fn tr(lang: &str, s: &str) -> String {
        crate::i18n::tr(lang, s).to_owned()
    }

    /// The document state the panel shows: its uid and identity epoch (Revert keeps the uid and renews the epoch).
    fn document(app: &DesignApp) -> Option<(u64, u64)> {
        app.session.active().map(|st| (st.uid, st.identity_epoch))
    }

    /// A panel action; `compact` is the small size of a row's actions.
    fn action(ui: &mut egui::Ui, id: egui::Id, label: String, enabled: bool, compact: bool, tip: Option<String>) -> bool {
        let button = Button::new(label).id(id).enabled(enabled);
        let button = if compact { button.size(ControlSize::Sm) } else { button };
        let button = match tip {
            Some(tip) => button.tooltip(tip),
            None => button,
        };
        button.show(ui).clicked() && enabled
    }

    /// The panel's primary action, bound to the document and its command.
    fn primary(app: &DesignApp, ui: &mut egui::Ui, command: &str, label: &str, enabled: bool, tip: Option<&str>) -> bool {
        let uid = app.session.active().map(|st| st.uid);
        let id = ui.make_persistent_id(("interactive_action", uid, command, "new"));
        let lang = &app.ui.language;
        action(ui, id, tr(lang, label), enabled, false, tip.map(|tip| tr(lang, tip)))
    }

    /// A row's action, bound to the document state, its command and the row's target.
    fn row_action(
        app: &DesignApp,
        ui: &mut egui::Ui,
        target: impl std::hash::Hash + std::fmt::Debug,
        command: &str,
        label: (&str, Option<&str>),
        enabled: bool,
        tip: Option<&str>,
    ) -> bool {
        let id = ui.make_persistent_id(("interactive_compact_action", document(app), command, target));
        let lang = &app.ui.language;
        let caption = match label {
            (label, Some(context)) => crate::i18n::tr_context(lang, label, context).to_owned(),
            (label, None) => tr(lang, label),
        };
        action(ui, id, caption, enabled, true, tip.map(|tip| tr(lang, tip)))
    }

    /// A row's name: a button at the reading start that takes the row's free width.
    fn name_button(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, name: String, tip: String) -> bool {
        Button::new(name).id_salt(salt).align(HAlign::Start).sizing(Sizing::FillWidth).tooltip(tip).show(ui).clicked()
    }

    /// The hint an empty list shows.
    fn empty(ui: &mut egui::Ui, text: String) {
        Text::new(text).id_salt("interactive_empty").role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
    }

    fn list(app: &mut DesignApp, command: &str) -> Vec<Value> {
        app.session.execute(command, &json!({})).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default()
    }

    fn run_all(app: &mut DesignApp, commands: Commands) {
        for (id, params) in commands {
            let _ = app.run(id, params);
        }
    }

    pub(super) fn hyperlinks(app: &mut DesignApp, ui: &mut egui::Ui) {
        let lang = app.ui.language.clone();
        let draft = egui::Id::unique("new_hyperlink_url");
        let mut url: String = ui.data(|d| d.get_temp(draft)).unwrap_or_else(|| "https://".into());
        let has_target = app.session.active().is_some_and(|d| d.selection.text.is_some_and(|t| !t.is_caret()) || !d.selection.items.is_empty());
        let uid = app.session.active().map(|st| st.uid);
        let links = list(app, "hyperlink.list");
        let anchors = if links.iter().any(|l| l["dest"]["kind"] == "anchor") { list(app, "anchor.list") } else { Vec::new() };
        let mut create = false;
        let mut commands = Commands::new();
        Stack::new().id_salt(("hyperlinks", document(app))).fill_width().show(ui, |ui, _| {
            Row::new().id_salt("hyperlink_new").fill_width().show(ui, |ui, _| {
                let id = ui.make_persistent_id(("hyperlink_url", uid));
                let name = tr(&lang, "URL");
                let out = TextField::new(name, Bind::given(url.clone())).id(id).limit(None).sizing(Sizing::FillWidth).show(ui);
                // An immediate UI draft, not a document edit: a typed proposal stays when Escape leaves the field, and
                // only New creates a hyperlink.
                if let Some(value) = out.value() {
                    url = value.clone();
                }
                create = primary(app, ui, "hyperlink.create", "New", has_target, Some("Hyperlink from the selected text or frames"));
            });
            Divider::horizontal().id_salt(("interactive_divider", 0)).show(ui);
            if links.is_empty() {
                empty(ui, tr(&lang, "No hyperlinks. Select text or a frame, type a URL and click New."));
            }
            for link in &links {
                let target = link["id"].clone();
                Row::new().id_salt(("hyperlink", target.to_string())).fill_width().show(ui, |ui, _| {
                    let name = link["name"].as_str().unwrap_or("").to_owned();
                    if name_button(ui, "hyperlink_source", name, dest_text(&lang, &link["dest"], &anchors)) {
                        commands.push(("hyperlink.goToSource", json!({"id": target})));
                    }
                    if row_action(app, ui, ("hyperlink", target.to_string()), "hyperlink.delete", ("Delete", None), true, None) {
                        commands.push(("hyperlink.delete", json!({"id": target})));
                    }
                });
            }
        });
        if create {
            let p = if let Some(m) = url.strip_prefix("mailto:") { json!({"email": m}) } else { json!({"url": url}) };
            if let Err(e) = app.run("hyperlink.create", p) {
                app.status_error("Hyperlinks", e);
            }
        }
        run_all(app, commands);
        ui.data_mut(|d| d.insert_temp(draft, url));
    }

    pub(super) fn bookmarks(app: &mut DesignApp, ui: &mut egui::Ui) {
        let lang = app.ui.language.clone();
        let marks = list(app, "bookmark.list");
        let (mut add, mut go, mut delete) = (false, None, None);
        Stack::new().id_salt(("bookmarks", document(app))).fill_width().show(ui, |ui, _| {
            add = primary(app, ui, "bookmark.add", "New Bookmark for This Page", true, None);
            Divider::horizontal().id_salt(("interactive_divider", 1)).show(ui);
            if marks.is_empty() {
                empty(ui, tr(&lang, "No bookmarks. They become the PDF outline."));
            }
            for (i, mark) in marks.iter().enumerate() {
                let page = mark["page"].as_u64().unwrap_or(0) as usize;
                let name = mark["name"].as_str();
                Row::new().id_salt(("bookmark", i, name, page)).fill_width().show(ui, |ui, _| {
                    let tip = format!("{} {}", tr(&lang, "Page"), app.session.page_label(page));
                    if name_button(ui, "bookmark_name", name.unwrap_or("").to_owned(), tip) {
                        go = Some(page);
                    }
                    // Bookmarks are deleted by their displayed index; the name and page bind a held press to the
                    // bookmark it was pressed on.
                    if row_action(app, ui, ("bookmark", i, name, page), "bookmark.delete", ("Delete", None), true, None) {
                        delete = Some(i);
                    }
                });
            }
        });
        if add {
            let page = crate::canvas::current_page(app).unwrap_or(0) + 1;
            let _ = app.run("bookmark.add", json!({"page": page}));
        }
        if let Some(page) = go {
            crate::canvas::go_to_page(app, page);
        }
        if let Some(index) = delete {
            let _ = app.run("bookmark.delete", json!({"index": index}));
        }
    }

    pub(super) fn articles(app: &mut DesignApp, ui: &mut egui::Ui) {
        let lang = app.ui.language.clone();
        let has_sel = app.session.active().is_some_and(|d| !d.selection.items.is_empty());
        let uid = app.session.active().map(|st| st.uid);
        let all = list(app, "article.list");
        let mut new = false;
        let mut commands = Commands::new();
        Stack::new().id_salt(("articles", document(app))).fill_width().show(ui, |ui, _| {
            new = primary(app, ui, "article.new", "New Article from Selection", has_sel, None);
            Divider::horizontal().id_salt(("interactive_divider", 2)).show(ui);
            if all.is_empty() {
                empty(ui, tr(&lang, "No articles: exports follow page order."));
            }
            for article in &all {
                let name = article["name"].as_str().unwrap_or("").to_string();
                let export = article["export"].as_bool().unwrap_or(true);
                Row::new().id_salt(("article", &name)).fill_width().show(ui, |ui, _| {
                    let include = tr(&lang, "Include when exporting");
                    let id = ui.make_persistent_id(("article_export", uid, &name));
                    let out = Checkbox::new(Bind::given(export)).id(id).description(include.clone()).tooltip(include.clone()).show(ui);
                    // The box alone, named for its article: the article's name follows it once, as its caption.
                    out.response.ctx.accesskit_node_builder(out.response.id, |node| node.set_label(format!("{include}: {name}")));
                    if let Some(&on) = out.events.committed().filter(|on| **on != export) {
                        commands.push(("article.options", json!({"name": name, "export": on})));
                    }
                    Text::new(name.clone()).id_salt("article_name").role(TypeRole::BodyStrong).show(ui);
                    let count = crate::i18n::count_label(&lang, "objects", article["items"].as_array().map_or(0, Vec::len));
                    Text::new(count).id_salt("article_count").role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                    if row_action(app, ui, ("article", &name), "article.add", ("Add", Some("article")), has_sel, Some("Add the selection")) {
                        commands.push(("article.add", json!({"name": name})));
                    }
                    if row_action(app, ui, ("article", &name), "article.delete", ("Delete", None), true, None) {
                        commands.push(("article.delete", json!({"name": name})));
                    }
                });
            }
        });
        if new {
            let _ = app.run("article.new", json!({}));
        }
        run_all(app, commands);
    }

    /// A Tags action: small, named in full (`name`) while it shows `painted`; `fill` takes the row's free width and is
    /// a quiet list row, any other is a framed button. Only an editable panel (enabled, not measuring) takes it.
    fn tag_action(ui: &mut egui::Ui, id: egui::Id, name: &str, painted: &str, enabled: bool, fill: bool) -> bool {
        let enabled = enabled && tags_editable(ui);
        let button = Button::new(name.to_owned())
            .painted(painted.to_owned())
            .id(id)
            .enabled(enabled)
            .size(ControlSize::Sm)
            .variant(if fill { Variant::GHOST } else { Variant::SECONDARY })
            .tooltip(name.to_owned());
        let button = if fill { button.align(HAlign::Start).sizing(Sizing::FillWidth) } else { button };
        button.show(ui).clicked() && enabled
    }

    /// How many cells of a frame's tables the Structure lists.
    const STRUCTURE_CELLS_MAX: usize = 600;
    /// The height the list of a frame's cells scrolls in.
    const STRUCTURE_CELLS_ROOM: f32 = 260.0;

    /// A Structure element's table cells (its ID, else column:row, and the start of its text), those of nested tables
    /// indented: click one to select it (a nested one: the cell holding it) and go to the frame it is laid out in.
    /// Read again when the document changes.
    fn structure_cells(app: &mut DesignApp, ui: &mut egui::Ui, id: egui::Id, frame: u64, enabled: bool) {
        let rev = app.session.active().map_or(0, |d| d.revision);
        let cached: Option<(u64, std::sync::Arc<Value>)> = ui.data(|d| d.get_temp(id));
        let cells = match cached {
            Some((r, v)) if r == rev => v,
            _ => {
                let v = std::sync::Arc::new(app.session.execute("xml.cells", &json!({"id": frame})).unwrap_or_default());
                ui.data_mut(|d| d.insert_temp(id, (rev, v.clone())));
                v
            }
        };
        let story = cells["story"].clone();
        let list = cells["cells"].as_array().map(Vec::as_slice).unwrap_or_default();
        let mut picked = None;
        Stack::new().id_salt(("tags_structure_cells", frame)).fill_width().scroll(Scroll::vertical()).room_height(STRUCTURE_CELLS_ROOM).show(
            ui,
            |ui, _| {
                for (at, c) in list.iter().take(STRUCTURE_CELLS_MAX).enumerate() {
                    let depth = c["depth"].as_u64().unwrap_or(0) as usize;
                    let name = match c["id"].as_str() {
                        Some(id) => id.to_string(),
                        None if depth == 0 => format!("{}:{}", c["col"], c["row"]),
                        None => "·".into(),
                    };
                    let label = format!("{}{name}  {}", "\u{2003}".repeat(depth + 1), c["text"].as_str().unwrap_or(""));
                    if Link::new(label).id(id.with(("cell", at))).sizing(Sizing::FillWidth).enabled(enabled).show(ui).clicked() && enabled {
                        picked = Some(c.clone());
                    }
                }
                if list.len() > STRUCTURE_CELLS_MAX {
                    let more = format!("… +{}", list.len() - STRUCTURE_CELLS_MAX);
                    Text::new(more).id_salt("tags_structure_cells_more").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                }
            },
        );
        if let Some(c) = picked
            && app.run("table.select", json!({"story": story, "table": c["table"], "row": c["row"], "col": c["col"]})).is_ok()
        {
            crate::canvas::go_to_item(app, designcraft_doc::ItemId(c["frame"].as_u64().unwrap_or(frame)));
        }
    }

    /// A Structure action: a framed Tags action that asks for key focus in this pass when `focus` is set. Returns
    /// whether it was pressed and whether it holds the focus.
    fn structure_action(ui: &mut egui::Ui, id: egui::Id, name: &str, enabled: bool, focus: bool) -> (bool, bool) {
        let enabled = enabled && tags_editable(ui);
        let button = Button::new(name.to_owned()).id(id).enabled(enabled).size(ControlSize::Sm).variant(Variant::SECONDARY).tooltip(name.to_owned());
        let button = if focus && enabled { button.request_focus(FocusRequest::Take) } else { button };
        let out = button.show(ui);
        (out.clicked() && enabled, out.has_focus())
    }

    /// The panel state a pass was drawn from. An action runs only while the document is still in that state, and a
    /// tag action only while the targets are too.
    struct Pass {
        snapshot: Option<(u64, u64, u64)>,
        targets: String,
        /// The base of the actions' ids: a press held over one state never lands on another's.
        actions: egui::Id,
    }

    impl Pass {
        fn current(&self, app: &DesignApp) -> bool {
            tags_identity(app) == self.snapshot
        }

        fn same_targets(&self, app: &DesignApp) -> bool {
            self.current(app) && tags_targets(app) == self.targets
        }
    }

    /// What a tag row tags: the selected text, else the selected page items, else the structural element selected in
    /// the panel.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum TagTarget {
        Text,
        Items,
        Element(u64),
        Nothing,
    }

    fn apply_tag(app: &mut DesignApp, target: TagTarget, tag: &str) {
        let result = match target {
            TagTarget::Text => app.run("xml.tagText", json!({"tag": tag})),
            TagTarget::Items => app.run("xml.tag", json!({"tag": tag})),
            TagTarget::Element(element) => app.run("xml.tag", json!({"tag": tag, "element": element})),
            TagTarget::Nothing => return,
        };
        if let Err(e) = result {
            app.status_error("Tags", e);
        }
    }

    /// A tag's colour (`[r, g, b]`) as a framework swatch; a tag without one keeps an empty swatch's place.
    fn swatch(color: &Value) -> IconSpec<'static> {
        let channels: Vec<u8> = color.as_array().into_iter().flatten().map(|v| v.as_u64().unwrap_or(0) as u8).collect();
        match channels.as_slice() {
            [r, g, b] => IconSpec::swatch(Srgba::rgb(f32::from(*r) / 255.0, f32::from(*g) / 255.0, f32::from(*b) / 255.0)),
            _ => IconSpec::empty_swatch(),
        }
    }

    /// One tag's row: its swatch, the action that tags `target` with it and, for a document tag, Delete. A preset
    /// not in the document has no Delete.
    fn tag_row(app: &mut DesignApp, ui: &mut egui::Ui, pass: &Pass, tag: &Value, target: TagTarget, deletable: bool) {
        let lang = app.ui.language.clone();
        let n = tag["name"].as_str().unwrap_or("").to_owned();
        let row = pass.actions.with(("tag", tag.to_string()));
        Row::new().id_salt(("tag", tag.to_string())).fill_width().show(ui, |ui, _| {
            Icon::new(swatch(&tag["color"])).id_salt("tag_color").show(ui);
            let name = format!("{} <{}>", tr(&lang, "Tag the selection"), n);
            let ready = tags_editable(ui) && target != TagTarget::Nothing && pass.current(app);
            if tag_action(ui, row.with("apply"), &name, &n, ready, true) && pass.same_targets(app) {
                apply_tag(app, target, &n);
            }
            if deletable {
                let name = format!("{} <{}>", tr(&lang, "Delete"), n);
                if tag_action(ui, row.with("delete"), &name, &tr(&lang, "Delete"), tags_editable(ui) && pass.current(app), false) && pass.current(app)
                {
                    let _ = app.run("xml.deleteTag", json!({"name": n}));
                }
            }
        });
    }

    /// One row of `xml.structure`'s `tree`, in pre-order.
    struct StructRow {
        element: Option<u64>,
        frame: Option<u64>,
        tag: String,
        depth: usize,
        kind: String,
        text: String,
        /// The whole row as the query gave it: a press binds to the row's full content.
        raw: String,
    }

    impl StructRow {
        fn parse(v: &Value) -> Self {
            StructRow {
                element: v["element"].as_u64(),
                frame: v["frame"].as_u64(),
                tag: v["tag"].as_str().unwrap_or("").to_owned(),
                depth: v["depth"].as_u64().map_or(0, |d| usize::try_from(d).unwrap_or(usize::MAX)),
                kind: v["kind"].as_str().unwrap_or("").to_owned(),
                text: v["text"].as_str().unwrap_or("").chars().take(40).collect(),
                raw: v.to_string(),
            }
        }

        /// A story's paragraph-mapped or inline-tagged text: shown, not selectable or editable.
        fn derived(&self) -> bool {
            self.kind == "text"
        }

        /// A structural element (an Article, a custom wrapper): it holds children and stands for no frame.
        fn structural(&self) -> bool {
            self.kind == "element"
        }

        fn key(&self) -> Option<StructKey> {
            if self.derived() {
                None
            } else if self.structural() {
                self.element.map(StructKey::Element)
            } else {
                self.frame.map(StructKey::Frame).or(self.element.map(StructKey::Element))
            }
        }

        /// The node reference the structure commands take.
        fn node(&self) -> Value {
            match self.element {
                Some(element) => json!({"element": element}),
                None => json!({"item": self.frame}),
            }
        }

        /// The painted text: the tag, then the text the node starts with.
        fn painted(&self) -> String {
            if self.structural() { format!("<{}>", self.tag) } else { format!("<{}> {}", self.tag, self.text) }
        }

        /// The row's shown and accessible name: the tag and text and the object or element the row stands for, so
        /// rows whose text starts alike stay apart.
        fn name(&self, lang: &str) -> String {
            match self.frame {
                Some(frame) => format!("{} {} (Object {frame})", tr(lang, "Structure"), self.painted()),
                None => format!("{} {} (Element {})", tr(lang, "Structure"), self.painted(), self.element.unwrap_or(0)),
            }
        }
    }

    /// A Structure row's key in the list: its place and its whole content, so a press held while the row's content
    /// changes lands on no row.
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    struct RowId {
        at: usize,
        raw: String,
    }

    /// The Structure tree as the rows of a list. A story's derived text rows show but take no lead, pick or activation.
    struct StructRows<'a>(&'a [StructRow]);

    impl StructRows<'_> {
        /// The row `id` names, while the tree still holds it with the same content.
        fn row(&self, id: &RowId) -> Option<&StructRow> {
            self.0.get(id.at).filter(|row| row.raw == id.raw)
        }
    }

    impl DisplayOrder<RowId> for StructRows<'_> {
        fn len(&self) -> usize {
            self.0.len()
        }

        fn key(&self, at: usize) -> RowId {
            RowId { at, raw: self.0[at].raw.clone() }
        }

        fn index_of(&self, key: &RowId) -> Option<usize> {
            self.row(key).map(|_| key.at)
        }

        fn depth(&self, at: usize) -> usize {
            self.0.get(at).map_or(0, |row| row.depth)
        }

        fn enabled(&self, at: usize) -> bool {
            self.0.get(at).is_some_and(|row| !row.derived())
        }
    }

    impl ItemSource<RowId> for StructRows<'_> {}

    fn structure_rows(structure: &Value) -> Vec<StructRow> {
        structure["tree"].as_array().into_iter().flatten().map(StructRow::parse).collect()
    }

    /// The row `tree[at]` is a child of: the nearest earlier row one level up; `None` for a child of the root.
    fn parent_of(tree: &[StructRow], at: usize) -> Option<usize> {
        let depth = tree[at].depth;
        if depth == 0 {
            return None;
        }
        (0..at).rev().find(|&i| tree[i].depth < depth)
    }

    /// The children of `parent` (`None`: the root), in order.
    fn children_of(tree: &[StructRow], parent: Option<usize>) -> Vec<usize> {
        let (start, depth) = match parent {
            Some(p) => (p + 1, tree[p].depth + 1),
            None => (0, 0),
        };
        let mut out = Vec::new();
        for (i, row) in tree.iter().enumerate().skip(start) {
            if row.depth < depth {
                break;
            }
            if row.depth == depth {
                out.push(i);
            }
        }
        out
    }

    /// The Move actions: id key, label, and what the move announces.
    const MOVES: [(&str, &str, &str); 4] = [
        ("move-up", "Move Up", "Moved <{tag}> up"),
        ("move-down", "Move Down", "Moved <{tag}> down"),
        ("move-in", "Move In", "Moved <{tag}> in"),
        ("move-out", "Move Out", "Moved <{tag}> out"),
    ];

    /// The `xml.moveElement` params of each of [`MOVES`] for `tree[at]`: up and down within its parent, into the
    /// structural element before it (at its end), out of its parent (right after it). `None` where the move is not
    /// possible: at either end, with no structural element before it, at the root.
    fn moves(tree: &[StructRow], at: usize) -> [Option<Value>; 4] {
        let node = tree[at].node();
        let id = |row: Option<usize>| row.and_then(|r| tree[r].element).map_or(Value::Null, Value::from);
        let to = |parent: Value, index: usize| Some(json!({"node": node, "parent": parent, "index": index}));
        let parent = parent_of(tree, at);
        let siblings = children_of(tree, parent);
        let Some(k) = siblings.iter().position(|&i| i == at) else { return Default::default() };
        let up = if k > 0 { to(id(parent), k - 1) } else { None };
        let down = if k + 1 < siblings.len() { to(id(parent), k + 1) } else { None };
        let into = k
            .checked_sub(1)
            .map(|before| siblings[before])
            .filter(|&before| tree[before].structural() && tree[before].element.is_some())
            .and_then(|before| to(id(Some(before)), children_of(tree, Some(before)).len()));
        let out = parent.and_then(|p| {
            let grand = parent_of(tree, p);
            let place = children_of(tree, grand).iter().position(|&i| i == p)?;
            to(id(grand), place + 1)
        });
        [up, down, into, out]
    }

    /// What Add Untagged Items says it did ("Added 3 stories and 2 figures"), or that nothing needed a tag.
    fn added(lang: &str, result: &Value) -> String {
        let count = |key: &str| result[key].as_u64().unwrap_or(0);
        let (stories, figures) = (count("stories"), count("figures"));
        if stories + figures == 0 {
            return tr(lang, "No untagged items");
        }
        let counted = |n: u64, one: &str, many: &str| if n == 1 { tr(lang, one) } else { tr(lang, many).replace("{n}", &n.to_string()) };
        tr(lang, "Added {stories} and {figures}")
            .replace("{stories}", &counted(stories, "1 story", "{n} stories"))
            .replace("{figures}", &counted(figures, "1 figure", "{n} figures"))
    }

    pub(super) fn tags(app: &mut DesignApp, ui: &mut egui::Ui) {
        let memory = ui.make_persistent_id("tags-workflow-current-draft");
        let snapshot = tags_identity(app);
        let document = snapshot.map(|(uid, epoch, _)| (uid, epoch));
        let Some(document_key) = document else {
            if tags_editable(ui) {
                ui.data_mut(|d| d.remove::<TagsWorkflowDraft>(memory));
            }
            return;
        };
        let Ok(info) = app.session.execute("xml.tags", &json!({})) else { return };
        let lang = app.ui.language.clone();
        let editable = tags_editable(ui);
        let root = ui.make_persistent_id(("tags-workflow", document_key));
        let targets = tags_targets(app);
        let has_sel = app.session.active().is_some_and(|d| !d.selection.items.is_empty());
        // Selected text is tagged inline instead of its frame; a caret alone is not a text range.
        let text_sel = app.session.active().and_then(|d| d.selection.text).is_some_and(|t| !t.range().is_empty());
        let mut draft = ui
            .data(|d| d.get_temp::<TagsWorkflowDraft>(memory))
            .filter(|d| d.document == document)
            .unwrap_or_else(|| TagsWorkflowDraft { document, ..Default::default() });
        let structure = app.session.execute("xml.structure", &json!({})).unwrap_or_default();
        let tree = structure_rows(&structure);
        // A row the structure no longer has is no longer selected.
        let selected = draft.selected.and_then(|key| tree.iter().position(|row| row.key() == Some(key)));
        if selected.is_none() {
            draft.selected = None;
        }
        let pass = Pass { snapshot, targets: targets.clone(), actions: root.with((snapshot, targets, info.to_string(), draft.selected)) };
        let actions = pass.actions;
        let target = if text_sel {
            TagTarget::Text
        } else if has_sel {
            TagTarget::Items
        } else {
            selected.filter(|&at| tree[at].structural()).and_then(|at| tree[at].element).map_or(TagTarget::Nothing, TagTarget::Element)
        };
        let move_params = selected.map(|at| moves(&tree, at)).unwrap_or_default();
        // Key focus goes back to the control an action left (its id changed with the edit). A Move Up or Move Down the
        // edit made impossible hands it to the other one, else to the moved row. A request that has not landed after a
        // few passes is dropped.
        let tries = draft.refocus.map_or(0, |(_, tries)| tries);
        let wants = match draft.refocus.map(|(r, _)| r).filter(|_| editable) {
            Some(Refocus::Action(key)) if MOVES.iter().position(|(k, ..)| *k == key).is_some_and(|i| move_params[i].is_none()) => {
                let other = match key {
                    "move-up" => Some(1),
                    "move-down" => Some(0),
                    _ => None,
                };
                match other.filter(|&i| move_params[i].is_some()) {
                    Some(i) => Some(Refocus::Action(MOVES[i].0)),
                    None => draft.selected.map(Refocus::Row),
                }
            }
            other => other,
        };
        let mut refocus = wants.map(|r| (r, tries.saturating_add(1))).filter(|(_, tries)| *tries <= 4);
        let wants = refocus.map(|(r, _)| r);
        Stack::new().id_salt(("tags", document_key)).fill_width().show(ui, |ui, _| {
            Row::new().id_salt("tags_new").fill_width().show(ui, |ui, _| {
                let enabled = tags_editable(ui);
                let name = tr(&lang, "New tag");
                let out = TextField::new(name.clone(), Bind::given(draft.name.clone()))
                    .id(root.with("new-name"))
                    .placeholder(name)
                    .limit(None)
                    .keeps_on_escape()
                    .enabled(enabled)
                    .sizing(Sizing::FillWidth)
                    .show(ui);
                if enabled && let Some(value) = out.value() {
                    draft.name = value.clone();
                }
                let new = tr(&lang, "New");
                if tag_action(ui, actions.with(("new", draft.name.clone())), &new, &new, editable, false)
                    && !draft.name.trim().is_empty()
                    && tags_identity(app) == snapshot
                {
                    match app.run("xml.newTag", json!({"name": draft.name.trim()})) {
                        Ok(_) => draft.name.clear(),
                        Err(e) => app.status_error("Tags", e),
                    }
                }
            });
            let doc_tags = info["tags"].as_array().cloned().unwrap_or_default();
            for tag in &doc_tags {
                tag_row(app, ui, &pass, tag, target, true);
            }
            // The presets the document does not hold yet, under their own caption, so they read apart by more than
            // their colours.
            let presets: Vec<Value> =
                info["presets"].as_array().into_iter().flatten().filter(|p| !doc_tags.iter().any(|t| t["name"] == p["name"])).cloned().collect();
            if !presets.is_empty() {
                Text::new(tr(&lang, "Preset tags")).id_salt("tags_presets_caption").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            }
            for preset in &presets {
                tag_row(app, ui, &pass, preset, target, false);
            }
            if has_sel || text_sel {
                let label = tr(&lang, "Untag Selection");
                if tag_action(ui, actions.with("untag"), &label, &label, editable && pass.current(app), false) && pass.same_targets(app) {
                    let _ = if text_sel { app.run("xml.tagText", json!({"tag": null})) } else { app.run("xml.tag", json!({"tag": null})) };
                }
            }
            {
                let label = tr(&lang, "Auto Tag Frames");
                let tip = tr(&lang, "Tags every untagged text and graphic frame: by its name in the Layers panel, else text_1, image_1, …");
                let enabled = editable && tags_identity(app) == snapshot && tags_editable(ui);
                let clicked = Button::new(label)
                    .id(actions.with("auto-tag"))
                    .enabled(enabled)
                    .size(ControlSize::Sm)
                    .variant(Variant::SECONDARY)
                    .tooltip(tip)
                    .show(ui)
                    .clicked();
                if clicked && enabled && tags_identity(app) == snapshot {
                    match app.run("xml.autoTag", json!({})) {
                        Ok(r) => {
                            let report = super::auto_tag_report(&app.ui.language, &r);
                            app.status(report);
                        }
                        Err(e) => app.status_error("Auto Tag Frames", e),
                    }
                }
            }
            let markers = app.ui.tag_markers;
            let enabled = editable && tags_identity(app) == snapshot && tags_editable(ui);
            let out = Checkbox::new(Bind::given(markers)).id(root.with("markers")).label(tr(&lang, "Show Tag Markers")).enabled(enabled).show(ui);
            if let Some(&on) = out.events.committed().filter(|on| **on != markers)
                && enabled
                && tags_identity(app) == snapshot
            {
                let _ = app.run("view.tagMarkers", json!({"on": on}));
            }
            Divider::horizontal().id_salt("tags_divider_structure").show(ui);
            Text::new(tr(&lang, "Structure")).id_salt("tags_structure_heading").role(TypeRole::BodyStrong).show(ui);
            Row::new().id_salt("tags_structure_actions").fill_width().wrap(true).show(ui, |ui, _| {
                let ready = editable && pass.current(app);
                let wanted = wants == Some(Refocus::Action("add-untagged"));
                let (pressed, focused) = structure_action(ui, actions.with("add-untagged"), &tr(&lang, "Add Untagged Items"), ready, wanted);
                if wanted && focused {
                    refocus = None;
                }
                if pressed && pass.current(app) {
                    match app.run("xml.addUntagged", json!({})) {
                        Ok(result) => {
                            announce(ui.ctx(), added(&lang, &result), Politeness::Polite);
                            refocus = Some((Refocus::Action("add-untagged"), 0));
                        }
                        Err(e) => app.status_error("Tags", e),
                    }
                }
                // An Article at the end, or around the selected row.
                let wanted = wants == Some(Refocus::Action("new-element"));
                let (pressed, focused) = structure_action(ui, actions.with("new-element"), &tr(&lang, "New Element"), ready, wanted);
                if wanted && focused {
                    refocus = None;
                }
                if pressed && pass.current(app) {
                    let params = match selected {
                        Some(at) => json!({"wrap": [tree[at].node()]}),
                        None => json!({}),
                    };
                    match app.run("xml.newElement", params) {
                        Ok(result) => {
                            // The new element is selected, as a click on its row would: tag rows retag it.
                            if let Some(element) = result["element"].as_u64() {
                                draft.selected = Some(StructKey::Element(element));
                            }
                            let _ = app.run("selection.set", json!({"ids": []}));
                            announce(ui.ctx(), tr(&lang, "Added element <{tag}>").replace("{tag}", "Article"), Politeness::Polite);
                            refocus = Some((Refocus::Action("new-element"), 0));
                        }
                        Err(e) => app.status_error("Tags", e),
                    }
                }
            });
            Text::new(structure["root"].as_str().unwrap_or("Root").to_owned())
                .id_salt("tags_structure_root")
                .role(TypeRole::Caption)
                .shade(Shade::Muted)
                .show(ui);
            if tree.is_empty() {
                empty(ui, tr(&lang, "No structure yet. Tag frames, or click Add Untagged Items."));
            } else {
                let rows = StructRows(&tree);
                let chosen = draft.selected;
                let chosen_at = chosen.and_then(|key| tree.iter().position(|row| row.key() == Some(key)));
                let mut selection = chosen_at.map_or_else(Selection::default, |at| Selection::single(rows.key(at)));
                let enabled = editable && pass.current(app) && tags_editable(ui);
                // Key focus comes back to the row an action left, as the list's lead.
                let focus_at = match wants {
                    Some(Refocus::Row(key)) if enabled => tree.iter().position(|row| row.key() == Some(key)),
                    _ => None,
                };
                // The id follows the structure's content, so a press held while it changes lands on no row; the
                // refocus above brings key focus back after a change.
                let list = List::<RowId>::new(tr(&lang, "Structure"))
                    .id(actions.with(("structure", structure.to_string())))
                    .select(SelectMode::Single)
                    .activate(ActivateOn::Click)
                    // The arrows move the lead only; a click, Enter or Space selects the row, as before.
                    .arrows_select(false)
                    .space(SpaceAction::ActivateLead)
                    .lead_on_open(LeadOnOpen::First)
                    .tree(true)
                    .natural_height(true)
                    .sizing(Sizing::FillWidth)
                    .enabled(enabled)
                    .selection(Bind::bound(&mut selection));
                let list = match focus_at {
                    Some(at) => list.keyboard_lead(Bind::given(Some(rows.key(at)))).request_focus(FocusRequest::Take),
                    None => list,
                };
                let out = list.show_items(ui, &rows, &mut |_, icx| {
                    let Some(row) = tree.get(icx.at) else { return ListRow::spacer() };
                    let base = ListRow::new(if row.derived() { row.painted() } else { row.name(&lang) }).depth(row.depth).state(icx.row.clone());
                    // The whole name wraps inside the row rather than eliding, so two elements whose previews start
                    // alike stay apart. The selected row is marked by a glyph as well as by the selection's fill.
                    let painted = if row.derived() {
                        Text::new(row.painted()).shade(Shade::Muted)
                    } else if row.key().is_some() && row.key() == chosen {
                        Text::new(format!("• {}", row.name(&lang)))
                    } else {
                        Text::new(row.name(&lang))
                    };
                    base.label_field(painted, |_| {})
                });
                if focus_at.is_some() && out.response.has_focus() {
                    refocus = None;
                }
                let activated = out.events.iter().find_map(|event| match event {
                    CollectionEvent::Activate(id) => rows.row(id).filter(|row| !row.derived()),
                    _ => None,
                });
                if let Some(row) = activated
                    && enabled
                    && pass.current(app)
                {
                    let key = row.key();
                    draft.selected = key;
                    refocus = key.map(|k| (Refocus::Row(k), 0));
                    // A structural row clears the page selection, so the tag rows retag it; a row that stands for a
                    // frame selects it and brings it into view.
                    match row.frame {
                        Some(frame) => super::go_to_element(app, frame),
                        None => {
                            let _ = app.run("selection.set", json!({"ids": []}));
                        }
                    }
                }
                // A tagged frame with tables opens to its cells.
                let cells_id = actions.with(("structure-cells", structure.to_string()));
                for el in structure["elements"].as_array().into_iter().flatten().filter(|el| el["tables"].as_u64().unwrap_or(0) > 0) {
                    let frame = el["id"].as_u64().unwrap_or(0);
                    let enabled = editable && pass.current(app) && tags_editable(ui);
                    let open_key = root.with(("structure-cells-open", frame));
                    let open = ui.data(|d| d.get_temp::<bool>(open_key)).unwrap_or(false);
                    let label = format!("{} {} (Object {})", if open { "▾" } else { "▸" }, tr(&lang, "Table Cells"), frame);
                    let toggled = Button::new(label)
                        .id(cells_id.with(("cells-toggle", frame)))
                        .enabled(enabled)
                        .size(ControlSize::Sm)
                        .variant(Variant::GHOST)
                        .show(ui)
                        .clicked();
                    if toggled && enabled {
                        ui.data_mut(|d| d.insert_temp(open_key, !open));
                    }
                    if open {
                        structure_cells(app, ui, cells_id.with(("cells", frame)), frame, enabled && pass.current(app));
                    }
                }
            }
            Row::new().id_salt("tags_structure_moves").fill_width().wrap(true).show(ui, |ui, _| {
                let ready = editable && pass.current(app);
                let tag = selected.map_or("", |at| tree[at].tag.as_str());
                for (i, &(key, label, said)) in MOVES.iter().enumerate() {
                    let wanted = wants == Some(Refocus::Action(key));
                    let (pressed, focused) = structure_action(ui, actions.with(key), &tr(&lang, label), ready && move_params[i].is_some(), wanted);
                    if wanted && focused {
                        refocus = None;
                    }
                    if pressed
                        && pass.current(app)
                        && let Some(params) = move_params[i].clone()
                    {
                        match app.run("xml.moveElement", params) {
                            Ok(_) => {
                                announce(ui.ctx(), tr(&lang, said).replace("{tag}", tag), Politeness::Polite);
                                refocus = Some((Refocus::Action(key), 0));
                            }
                            Err(e) => app.status_error("Tags", e),
                        }
                    }
                }
                let wanted = wants == Some(Refocus::Action("delete-element"));
                let (pressed, focused) =
                    structure_action(ui, actions.with("delete-element"), &tr(&lang, "Delete Element"), ready && selected.is_some(), wanted);
                if wanted && focused {
                    refocus = None;
                }
                if pressed
                    && pass.current(app)
                    && let Some(at) = selected
                {
                    match app.run("xml.deleteElement", json!({"node": tree[at].node()})) {
                        Ok(_) => {
                            announce(ui.ctx(), tr(&lang, "Deleted element <{tag}>").replace("{tag}", tag), Politeness::Polite);
                            draft.selected = None;
                            // Delete is disabled with nothing selected; focus stays in the Structure section.
                            refocus = Some((Refocus::Action("new-element"), 0));
                        }
                        Err(e) => app.status_error("Tags", e),
                    }
                }
            });
            // Validation results stay until the next validation or an explicit Load or Delete DTD.
            Row::new().id_salt("tags_dtd").fill_width().wrap(true).show(ui, |ui, _| {
                let label = tr(&lang, "Load DTD…");
                if tag_action(ui, actions.with("load-dtd"), &label, &label, editable && tags_identity(app) == snapshot, false)
                    && tags_identity(app) == snapshot
                {
                    draft.problems = None;
                    ask_then_run(app, "dtd", "Load DTD", |path| ("xml.loadDtd", json!({"path": path})));
                }
                let has_dtd = info["dtd"].as_bool().unwrap_or(false);
                let label = tr(&lang, "Validate");
                if tag_action(ui, actions.with("validate"), &label, &label, editable && has_dtd && tags_identity(app) == snapshot, false)
                    && tags_identity(app) == snapshot
                    && let Ok(v) = app.session.execute("xml.validate", &json!({}))
                {
                    draft.problems = Some(
                        v["problems"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|p| format!("{}: {}", p["path"].as_str().unwrap_or(""), p["message"].as_str().unwrap_or("")))
                            .collect(),
                    );
                }
                if has_dtd {
                    let label = tr(&lang, "Delete DTD");
                    if tag_action(ui, actions.with("delete-dtd"), &label, &label, editable && tags_identity(app) == snapshot, false)
                        && tags_identity(app) == snapshot
                    {
                        let _ = app.run("xml.deleteDtd", json!({}));
                        draft.problems = None;
                    }
                }
            });
            match &draft.problems {
                Some(problems) if problems.is_empty() => {
                    Text::new(tr(&lang, "The structure is valid.")).id_salt("tags_valid").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                }
                Some(problems) => {
                    for (at, p) in problems.iter().enumerate() {
                        Text::new(format!("⚠ {p}")).id_salt(("tags_problem", at)).role(TypeRole::Caption).sizing(Sizing::FillWidth).show(ui);
                    }
                }
                None => {}
            }
            Divider::horizontal().id_salt("tags_divider_xml").show(ui);
            Row::new().id_salt("tags_xml").fill_width().wrap(true).show(ui, |ui, _| {
                for (key, label) in [("export-xml", "Export XML…"), ("import-xml", "Import XML…")] {
                    let label = tr(&lang, label);
                    if tag_action(ui, actions.with(key), &label, &label, editable && tags_identity(app) == snapshot, false)
                        && tags_identity(app) == snapshot
                    {
                        if key == "export-xml" {
                            let _ = app.run("app.exportXml", json!({}));
                        } else {
                            super::import_xml(app);
                        }
                    }
                }
            });
        });
        // Room under the last row, so the panel does not end at the window's edge.
        ui.add_space(8.0);
        if editable && tags_identity(app).map(|(uid, epoch, _)| (uid, epoch)) == document {
            draft.refocus = refocus;
            ui.data_mut(|d| d.insert_temp(memory, draft));
        }
    }
}

/// Asks for a file for `purpose`, then runs the command `command(path)` names; a failure shows
/// in the status line as `feature`'s.
#[track_caller]
fn ask_then_run(app: &mut DesignApp, purpose: &str, feature: &'static str, command: impl FnOnce(String) -> (&'static str, Value) + 'static) {
    let asked = app.ask_open(purpose, Bound::Document, move |app, path| {
        let (id, params) = command(path);
        if let Err(e) = app.run(id, params) {
            app.status_error(feature, e);
        }
        Ok(Value::Null)
    });
    if let Err(e) = asked {
        app.status_error(feature, e);
    }
}

/// Local adapters for the remaining interactive workflow. Never share pending input across
/// documents, replacements, selected target sets or action/form kinds.
struct InteractiveFields {
    identity: egui::Id,
}

impl InteractiveFields {
    fn new(app: &DesignApp, ui: &egui::Ui, mode: impl std::hash::Hash + std::fmt::Debug) -> Self {
        let document = app.session.active().map(|st| (st.uid, st.identity_epoch));
        let targets = app.session.active().map(|st| st.selection.items.iter().map(|id| id.0).collect::<Vec<_>>());
        Self { identity: ui.make_persistent_id(("interactive-fields", document, targets, mode)) }
    }

    fn id(&self, key: &str) -> egui::Id {
        self.identity.with(key)
    }

    /// Whether a pass may edit: never while sizing or measuring, nor under a disabled parent.
    fn editable(ui: &egui::Ui) -> bool {
        if ui.is_sizing_pass() {
            return false;
        }
        if craft_ui_widgets::runtime::measure::active(ui.ctx()) {
            return false;
        }
        ui.is_enabled()
    }
}

#[derive(Clone)]
struct InteractiveDraft<T> {
    identity: egui::Id,
    source: T,
    value: T,
}

impl<T: Clone + PartialEq + Send + Sync + 'static> InteractiveDraft<T> {
    fn read(ui: &egui::Ui, key: egui::Id, identity: egui::Id, source: T) -> Self {
        ui.data(|data| data.get_temp::<Self>(key)).filter(|draft| draft.identity == identity && draft.source == source).unwrap_or_else(|| Self {
            identity,
            source: source.clone(),
            value: source,
        })
    }
}

/// The framework forms of the panels below.
#[path = "interactive_b.rs"]
mod framework_b;

/// Object States panel: the selected multi-state object's states (click to show one).
pub fn states(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework_b::states(app, ui);
    bottom_inset(ui);
}

/// Buttons and Forms panel: the selected object's events, their action lists and its form field.
pub fn buttons(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework_b::buttons(app, ui);
    bottom_inset(ui);
}

/// Liquid page rules in InDesign's order, with their menu labels.
pub const LIQUID_RULES: [(designcraft_doc::LiquidRule, &str); 5] = [
    (designcraft_doc::LiquidRule::Off, "Off"),
    (designcraft_doc::LiquidRule::Scale, "Scale"),
    (designcraft_doc::LiquidRule::ReCenter, "Re-center"),
    (designcraft_doc::LiquidRule::ObjectBased, "Object-based"),
    (designcraft_doc::LiquidRule::GuideBased, "Guide-based"),
];

/// A liquid page rule's menu label.
pub fn liquid_rule_label(rule: designcraft_doc::LiquidRule) -> &'static str {
    LIQUID_RULES.iter().find(|(r, _)| *r == rule).map_or("Off", |(_, l)| l)
}

/// Whether page `abs` follows the object-based rule (its own, or its parent page's).
fn object_based(d: &designcraft_doc::Document, abs: usize) -> bool {
    use designcraft_doc::LiquidRule as L;
    let Some((si, pi)) = d.page_loc(abs) else { return false };
    match d.spreads[si].pages[pi].liquid {
        L::ObjectBased => true,
        L::ControlledByParent => {
            d.parent_page_for(abs).and_then(|(ppi, ppg)| d.parents.get(ppi)?.pages.get(ppg).map(|p| p.liquid == L::ObjectBased)).unwrap_or(false)
        }
        _ => false,
    }
}

/// Liquid Layout panel, laid out as InDesign's: the page's Liquid Page Rule (with "Page: n"),
/// Content › Auto-Fit, and Object Constraints › Resize with Page (Height, Width) and Pin (Top,
/// Left, Bottom, Right) for the selected object on an object-based page. The page's liquid
/// guides follow (Create Alternate Layout is in the Layout menu).
pub fn liquid(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework_b::liquid(app, ui);
    bottom_inset(ui);
}

/// Media panel: the selected video or sound's playback options and poster.
pub fn media(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework_b::media(app, ui);
    bottom_inset(ui);
}

/// Page Transitions panel: the current spread's transition for interactive PDF.
pub fn transitions(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework_b::transitions(app, ui);
    bottom_inset(ui);
}

fn track_identity(app: &DesignApp) -> Option<(u64, u64, u64)> {
    app.session.active().map(|st| (st.uid, st.identity_epoch, st.revision))
}

fn track_row_name(action: &str, change: &Value) -> String {
    let preview: String = change["text"].as_str().unwrap_or("").chars().take(40).collect();
    format!(
        "{} {} change in story {} [{}..{}]: {}",
        action,
        change["kind"].as_str().unwrap_or(""),
        change["story"],
        change["start"],
        change["end"],
        preview.replace('\n', "¶")
    )
}

/// Track Changes panel: tracking on/off and each change with Accept / Reject.
pub fn track_changes(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework_b::track_changes(app, ui);
    bottom_inset(ui);
}

#[cfg(test)]
#[path = "interactive_tests_b.rs"]
mod framework_tests_b;

/// Selects a Structure element's frame and scrolls to it.
fn go_to_element(app: &mut DesignApp, id: u64) {
    if app.run("selection.set", json!({"ids": [id]})).is_ok() {
        crate::canvas::go_to_item(app, designcraft_doc::ItemId(id));
        // Leaving parent-page editing on the way clears the selection: the frame again.
        let _ = app.run("selection.set", json!({"ids": [id]}));
    }
}

/// The status line for `xml.autoTag`'s result: how many frames it tagged.
pub(crate) fn auto_tag_report(lang: &str, r: &Value) -> String {
    let n = r["tagged"].as_array().map_or(0, Vec::len);
    let what = if n == 0 {
        crate::i18n::tr(lang, "no untagged frames").to_string()
    } else {
        crate::i18n::tr(lang, "{n} frames tagged").replace("{n}", &n.to_string())
    };
    format!("{}: {what}", crate::i18n::tr(lang, "Auto Tag Frames"))
}

/// File ▸ Import XML… and the Tags panel's button: asks for the XML file, imports it and says in
/// the status line what was placed and what wasn't.
pub fn import_xml(app: &mut DesignApp) {
    let asked = app.ask_open("xml", Bound::Document, |app, path| {
        match app.run("file.importXml", json!({"path": path})) {
            Ok(r) => {
                let report = import_report(&app.ui.language, &r);
                app.status(report);
            }
            Err(e) => app.status_error("Import XML", e),
        }
        Ok(Value::Null)
    });
    if let Err(e) = asked {
        app.status_error("Import XML", e);
    }
}

/// The status line for `file.importXml`'s result: how many elements were placed, which tags found
/// no frame, and the first image that couldn't be placed.
pub(crate) fn import_report(lang: &str, r: &Value) -> String {
    let tr = |s| crate::i18n::tr(lang, s);
    let n = |key: &str| r[key].as_u64().unwrap_or(0).to_string();
    let mut parts = vec![tr("{n} placed").replace("{n}", &n("placed"))];
    let tags: Vec<&str> = r["unmatchedTags"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if r["unmatched"].as_u64().unwrap_or(0) > 0 {
        parts.push(tr("{n} without a free tagged frame ({tags})").replace("{n}", &n("unmatched")).replace("{tags}", &tags.join(", ")));
    }
    let failed = r["failed"].as_array().map_or(&[][..], Vec::as_slice);
    if let Some(first) = failed.first() {
        let what = format!("{}: {}", first["tag"].as_str().unwrap_or(""), first["error"].as_str().unwrap_or(""));
        parts.push(tr("{n} images not placed ({first})").replace("{n}", &failed.len().to_string()).replace("{first}", &what));
    }
    format!("{}: {}", tr("Import XML"), parts.join(", "))
}

#[cfg(test)]
mod import_xml_tests {
    use serde_json::json;

    use super::*;
    use crate::app::file_dialogs::testing::answer_with;

    #[test]
    fn the_report_names_unmatched_tags_and_the_first_failed_image() {
        let ok = json!({"placed": 18, "unmatched": 0, "unmatchedTags": [], "failed": []});
        assert_eq!(import_report("", &ok), "Import XML: 18 placed");
        let bad = json!({
            "placed": 15, "unmatched": 3, "unmatchedTags": ["pictogram_1", "pictogram_2"],
            "failed": [{"tag": "logo", "href": "x.eps", "error": "can't read x.eps"}]
        });
        assert_eq!(
            import_report("", &bad),
            "Import XML: 15 placed, 3 without a free tagged frame (pictogram_1, pictogram_2), 1 images not placed (logo: can't read x.eps)"
        );
    }

    /// File › Import XML… asks for the file with a picker (not a field to type the path into)
    /// and reports what the import did in the status line.
    #[test]
    fn the_menu_asks_for_the_file_and_reports_in_the_status_line() {
        let dir = tempfile::tempdir().unwrap();
        let xml = dir.path().join("content.xml");
        std::fs::write(&xml, "<Root><headline>New</headline><photo href=\"missing.png\"/><extra>x</extra></Root>").unwrap();
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.answer_dialogs(answer_with(Some(xml.to_string_lossy().to_string())));
        app.run("file.new", json!({})).unwrap();
        let head = app.run("frame.create", json!({"rect": [72, 72, 400, 120], "content": "text", "text": "Old", "caret": false})).unwrap();
        let photo = app.run("frame.create", json!({"rect": [72, 200, 300, 400], "content": "graphic"})).unwrap();
        app.run("xml.tag", json!({"tag": "headline", "ids": [head["id"]]})).unwrap();
        app.run("xml.tag", json!({"tag": "photo", "ids": [photo["id"]]})).unwrap();

        crate::menus::activate(&mut app, "file.importXml", &Value::Null);
        assert!(app.ui.dialog.is_none(), "no typed-path dialog");
        assert!(app.file_dialogs_pending(), "a file picker is asked for");
        app.settle_dialogs();
        let status = app.ui.status.clone();
        assert!(status.starts_with("Import XML: 1 placed, 1 without a free tagged frame (extra), 1 images not placed (photo: "), "{status}");
        let story = app.run("story.get", json!({"story": head["story"]})).unwrap();
        assert_eq!(story["text"], "New");
    }
}

#[cfg(test)]
mod hyperlink_dest_tests {
    use designcraft_engine::Session;
    use serde_json::json;

    /// The Hyperlinks panel names a link's text anchor, and says so once the anchor's text is gone.
    #[test]
    fn an_anchor_destination_shows_its_anchor_or_that_it_is_missing() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [20, 20, 280, 100], "content": "text", "text": "Target here, link there"})).unwrap();
        let story = f["story"].as_u64().unwrap();
        s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 6})).unwrap();
        let anchor = s.execute("anchor.create", &json!({"name": "Target"})).unwrap();
        let text = |s: &Session| s.doc().unwrap().doc.story(designcraft_doc::StoryId(story)).unwrap().text.clone();
        let link = text(&s).find("link").unwrap();
        s.execute("text.select", &json!({"story": story, "anchor": link, "focus": link + 4})).unwrap();
        s.execute("hyperlink.create", &json!({"anchor": anchor["id"].clone()})).unwrap();
        let shown = |s: &mut Session| {
            let links = s.execute("hyperlink.list", &json!({})).unwrap();
            let anchors = s.execute("anchor.list", &json!({})).unwrap();
            super::dest_text("en", &links[0]["dest"], anchors.as_array().map_or(&[][..], Vec::as_slice))
        };
        let live = shown(&mut s);
        assert!(live.contains("Target") && !live.contains("kind"), "{live}");

        let end = text(&s).find(" here").unwrap();
        s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": end})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        assert!(!text(&s).contains(designcraft_doc::ANCHOR_MARK), "the anchor's text is gone");
        let gone = shown(&mut s);
        assert!(!gone.contains("Target") && !gone.contains("kind"), "{gone}");
    }
}

#[cfg(test)]
mod liquid_panel_tests {
    use egui_kittest::{Harness, kittest::Queryable};
    use serde_json::json;

    use super::*;

    #[test]
    fn object_constraints_set_the_selected_objects_pins_and_resizing() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let id = app.run("frame.create", json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(260.0, 420.0)).build_ui_state(
            |ui, app: &mut DesignApp| {
                let key = egui::Id::unique("test_fonts");
                if ui.data(|d| d.get_temp::<bool>(key)).is_none() {
                    crate::theme::install_fonts(ui.ctx(), "");
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ui.data_mut(|d| d.insert_temp(key, true));
                    return;
                }
                liquid(app, ui);
            },
            app,
        );
        h.run_steps(3);
        let l = |h: &Harness<'_, DesignApp>| h.state().session.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().liquid;
        // With the rule off the constraints don't apply.
        h.get_by_label("Right").click();
        h.run_steps(2);
        assert_eq!(l(&h), None);
        h.state_mut().run("liquid.pageRule", json!({"rule": "objectBased"})).unwrap();
        h.run_steps(2);
        h.get_by_label("Right").click();
        h.run_steps(2);
        h.get_by_label("Width").click();
        h.run_steps(2);
        let v = l(&h).unwrap();
        assert!(v.pin_right && !v.resize_width && v.resize_height, "{v:?}");
        let _ = h.get_by_label("Auto-Fit");
    }
}

#[cfg(test)]
mod ui223_interactive_actions_tests {
    use super::*;
    use designcraft_doc::{HyperlinkDest, HyperlinkSource, ItemId, StoryId};
    use egui::{Event, Key, Modifiers, PointerButton};
    use egui_kittest::{Harness, kittest::Queryable};
    use std::sync::Arc;

    fn app() -> DesignApp {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"title": "Interactive", "pages": 3})).unwrap();
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::pos2(500.0, 0.0), egui::vec2(600.0, 700.0)));
        app
    }

    fn frame_item(app: &mut DesignApp, x: i32) -> ItemId {
        ItemId(app.run("frame.create", json!({"rect": [x, 72, x + 72, 144]})).unwrap()["id"].as_u64().unwrap())
    }

    fn region() -> egui::Id {
        egui::Id::NULL.with("ui223_interactive_actions_region")
    }

    /// A real installed Arabic face is an explicit native fixture precondition, not an OS
    /// package install or a synthetic glyph map. The app's current SYSTEM_UI_FONTS list lacks
    /// Arab without optional CRAFT_FONTS; retain all its current definitions and add this face
    /// using the app's existing FontDb and baseline-aware fallback API.
    fn install_arabic_fixture(ctx: &egui::Context, language: &str) {
        #[cfg(target_os = "macos")]
        let family = "Geeza Pro";
        #[cfg(target_os = "windows")]
        let family = "Segoe UI";
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let family = "DejaVu Sans";
        let db = designcraft_fonts::FontDb::global();
        assert!(db.has_family(family), "the native Arabic fixture requires the already-installed {family}; do not skip Arabic or substitute tofu");
        let face = db.face(family, "Regular");
        assert!(face.family.eq_ignore_ascii_case(family), "the named fixture must resolve to {family}, not {}", face.family);
        assert!(
            !face.is_placeholder() && face.covers('\u{0627}') && face.covers('\u{0625}'),
            "the Arabic face must contain real U+0627 and U+0625 glyphs"
        );
        for key in [
            "URL",
            "New",
            "Hyperlink from the selected text or frames",
            "No hyperlinks. Select text or a frame, type a URL and click New.",
            "Delete",
            "New Bookmark for This Page",
            "Page",
            "No bookmarks. They become the PDF outline.",
            "New Article from Selection",
            "No articles: exports follow page order.",
            "Include when exporting",
            "Add",
            "Add the selection",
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
            "Interactive Arabic fixture: real existing {} {}, face {}, {} font bytes, explicit Interactive alphabetic-glyph coverage checked",
            face.family,
            face.style,
            face.index(),
            face.data().len()
        );
    }

    fn harness(mut app: DesignApp, panel: fn(&mut DesignApp, &mut egui::Ui)) -> Harness<'static, DesignApp> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut locale_fonts_ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(500.0, 700.0)).build_ui_state(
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
                let parent = ui.max_rect();
                ui.data_mut(|data| data.insert_temp(region().with("actual_parent"), parent));
                let _ = craft_ui_widgets::runtime::inspect::record(ui, region(), |ui| panel(app, ui));
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 3);
        h
    }

    fn input(h: &mut Harness<'_, DesignApp>, event: Option<Event>) {
        let mut raw = std::mem::take(h.input_mut());
        if let Some(event) = event {
            raw.events.push(event);
        }
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }

    fn idle(h: &mut Harness<'_, DesignApp>, n: usize) {
        for _ in 0..n {
            input(h, None);
        }
    }

    fn click_rect(h: &mut Harness<'_, DesignApp>, rect: egui::Rect) {
        let pos = rect.center();
        input(h, Some(Event::PointerMoved(pos)));
        for pressed in [true, false] {
            input(h, Some(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }));
        }
        idle(h, 3);
    }

    fn click(h: &mut Harness<'_, DesignApp>, label: &str) {
        let rect = h.get_by_label(label).rect();
        click_rect(h, rect);
    }

    fn key_mod(h: &mut Harness<'_, DesignApp>, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            input(h, Some(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }));
        }
        input(h, Some(Event::ModifiersChanged(Modifiers::NONE)));
        idle(h, 2);
    }

    fn key(h: &mut Harness<'_, DesignApp>, key: Key) {
        key_mod(h, key, Modifiers::NONE);
    }

    fn type_url(h: &mut Harness<'_, DesignApp>, value: &str) {
        let name = crate::i18n::tr(&h.state().ui.language, "URL");
        let rect = h.get_by_role_and_label(egui::accesskit::Role::TextInput, name).rect();
        click_rect(h, rect);
        key_mod(h, Key::A, Modifiers::COMMAND);
        input(h, Some(Event::Text(value.into())));
        idle(h, 2);
    }

    fn sdk_button(h: &Harness<'_, DesignApp>, label: &str) -> craft_ui_widgets::runtime::inspect::Element {
        craft_ui_widgets::runtime::inspect::recorded(&h.ctx, region())
            .unwrap()
            .elements
            .iter()
            .find(|e| e.component == "Button" && e.facts.as_ref().and_then(|f| f.name.as_deref()) == Some(label))
            .unwrap()
            .clone()
    }

    fn export_checkbox(h: &Harness<'_, DesignApp>, name: &str) -> craft_ui_widgets::runtime::inspect::Element {
        let y = h.get_by_label(name).rect().center().y;
        craft_ui_widgets::runtime::inspect::recorded(&h.ctx, region())
            .unwrap()
            .elements
            .iter()
            .find(|e| e.component == "Checkbox" && e.rect.y_range().contains(y))
            .unwrap()
            .clone()
    }

    fn undo(app: &DesignApp) -> usize {
        app.session.active().unwrap().history.undo.len()
    }
    fn count(app: &DesignApp, command: &str) -> usize {
        app.session.journal.iter().filter(|(id, _)| id == command).count()
    }
    fn last(app: &DesignApp, command: &str, payload: Value) {
        assert_eq!(app.session.journal.last(), Some(&(command.to_owned(), payload)));
    }
    fn no_idle_replay(h: &mut Harness<'_, DesignApp>) {
        let journal = h.state().session.journal.clone();
        let steps = undo(h.state());
        idle(h, 5);
        assert_eq!(h.state().session.journal, journal);
        assert_eq!(undo(h.state()), steps);
    }

    #[test]
    fn ui223_interactive_hyperlink_frame_url_and_correct_duplicate_delete_undo() {
        let mut app = app();
        let item = frame_item(&mut app, 72);
        app.run("selection.set", json!({"ids": [item.0]})).unwrap();
        let mut h = harness(app, hyperlinks);
        let steps = undo(h.state());
        type_url(&mut h, "https://example.com/layout?q=a%20b#part");
        assert_eq!(undo(h.state()), steps, "typing edits only the UI draft");
        let new = sdk_button(&h, "New");
        click_rect(&mut h, new.rect);
        last(h.state(), "hyperlink.create", json!({"url": "https://example.com/layout?q=a%20b#part"}));
        let first = h.state().session.active().unwrap().doc.hyperlinks[0].id;
        assert!(matches!(h.state().session.active().unwrap().doc.hyperlinks[0].source, HyperlinkSource::Item { id } if id == item));
        assert_eq!(undo(h.state()), steps + 1);
        no_idle_replay(&mut h);
        click(&mut h, "New");
        let second = h.state().session.active().unwrap().doc.hyperlinks[1].id;
        assert_ne!(first, second);
        // Existing selectable source navigation remains the app's, not an SDK list rewrite.
        frame_item(h.state_mut(), 300);
        idle(&mut h, 2);
        let source = h.get_all_by_label("https://example.com/layout?q=a%20b#part").next().unwrap().rect();
        click_rect(&mut h, source);
        last(h.state(), "hyperlink.goToSource", json!({"id": first}));
        assert_eq!(h.state().session.active().unwrap().selection.items, vec![item]);
        let rect = h.get_all_by_label("Delete").nth(1).unwrap().rect();
        let steps = undo(h.state());
        click_rect(&mut h, rect);
        last(h.state(), "hyperlink.delete", json!({"id": second}));
        let links = &h.state().session.active().unwrap().doc.hyperlinks;
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].id, first);
        assert_eq!(undo(h.state()), steps + 1);
        no_idle_replay(&mut h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().session.active().unwrap().doc.hyperlinks[1].id, second);
    }

    #[test]
    fn ui223_interactive_hyperlink_text_mailto_natural_tab_enter_once() {
        let mut app = app();
        let made = app.run("frame.create", json!({"rect": [72, 72, 300, 140], "content": "text", "text": "Read this text"})).unwrap();
        let story = StoryId(made["story"].as_u64().unwrap());
        app.run("text.select", json!({"story": story.0, "anchor": 0, "focus": 4})).unwrap();
        let mut h = harness(app, hyperlinks);
        type_url(&mut h, "mailto:Case+layout@example.com?subject=Hello%20there");
        let new = sdk_button(&h, "New");
        for _ in 0..8 {
            key(&mut h, Key::Tab);
            if h.ctx.memory(|m| m.focused()) == Some(new.id) {
                break;
            }
        }
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(new.id), "natural Tab reaches the real New button");
        let steps = undo(h.state());
        let commands = count(h.state(), "hyperlink.create");
        key(&mut h, Key::Enter);
        last(h.state(), "hyperlink.create", json!({"email": "Case+layout@example.com?subject=Hello%20there"}));
        let doc = &h.state().session.active().unwrap().doc;
        assert_eq!(doc.hyperlinks.len(), 1);
        assert!(matches!(doc.hyperlinks[0].source, HyperlinkSource::Text { story: sid, start: 0, end: 4 } if sid == story));
        assert!(matches!(&doc.hyperlinks[0].dest, HyperlinkDest::Email(email) if email == "Case+layout@example.com?subject=Hello%20there"));
        assert_eq!(undo(h.state()), steps + 1);
        assert_eq!(count(h.state(), "hyperlink.create"), commands + 1);
        no_idle_replay(&mut h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert!(h.state().session.active().unwrap().doc.hyperlinks.is_empty());
    }

    #[test]
    fn ui223_interactive_hyperlink_disabled_and_refused_url_do_not_edit() {
        let mut h = harness(app(), hyperlinks);
        let new = sdk_button(&h, "New");
        assert!(new.facts.as_ref().unwrap().disabled);
        let journal = h.state().session.journal.clone();
        click_rect(&mut h, new.rect);
        assert_eq!(h.state().session.journal, journal);
        let item = frame_item(h.state_mut(), 72);
        h.state_mut().run("selection.set", json!({"ids": [item.0]})).unwrap();
        idle(&mut h, 2);
        type_url(&mut h, "javascript:alert(1)");
        let before = Arc::clone(&h.state().session.active().unwrap().doc);
        let steps = undo(h.state());
        click(&mut h, "New");
        assert!(Arc::ptr_eq(&h.state().session.active().unwrap().doc, &before));
        assert_eq!(undo(h.state()), steps);
        assert!(h.state().ui.status.contains("`url` must start with"));
        assert!(h.state().session.active().unwrap().doc.hyperlinks.is_empty());
        no_idle_replay(&mut h);
    }

    #[test]
    fn ui223_interactive_url_draft_escape_and_long_address_are_preserved() {
        let mut app = app();
        frame_item(&mut app, 72);
        let mut h = harness(app, hyperlinks);
        let value = format!("https://example.com/{}", "a".repeat(1200));
        type_url(&mut h, &value);
        let steps = undo(h.state());
        key(&mut h, Key::Escape);
        let draft: String = h.ctx.data(|d| d.get_temp(egui::Id::unique("new_hyperlink_url"))).unwrap();
        assert_eq!(draft, value, "Escape does not roll back the immediate UI draft or truncate it at 1024 characters");
        assert_eq!(undo(h.state()), steps);
        click(&mut h, "New");
        last(h.state(), "hyperlink.create", json!({"url": value}));
        no_idle_replay(&mut h);
    }

    #[test]
    fn ui223_interactive_bookmark_current_page_navigation_and_index_delete() {
        let mut app = app();
        crate::canvas::go_to_page(&mut app, 1);
        assert_eq!(crate::canvas::current_page(&app), Some(1));
        let mut h = harness(app, bookmarks);
        let steps = undo(h.state());
        let new = sdk_button(&h, "New Bookmark for This Page");
        click_rect(&mut h, new.rect);
        last(h.state(), "bookmark.add", json!({"page": 2}));
        assert_eq!(h.state().session.active().unwrap().doc.bookmarks[0].page, 1);
        assert_eq!(undo(h.state()), steps + 1);
        crate::canvas::go_to_page(h.state_mut(), 2);
        click(&mut h, "New Bookmark for This Page");
        assert_eq!(h.state().session.active().unwrap().doc.bookmarks[1].page, 2);
        crate::canvas::go_to_page(h.state_mut(), 0);
        let steps = undo(h.state());
        click(&mut h, "Bookmark 1");
        assert_eq!(crate::canvas::current_page(h.state()), Some(1));
        assert_eq!(undo(h.state()), steps, "navigation is not an edit");
        let rect = h.get_all_by_label("Delete").nth(1).unwrap().rect();
        click_rect(&mut h, rect);
        last(h.state(), "bookmark.delete", json!({"index": 1}));
        assert_eq!(h.state().session.active().unwrap().doc.bookmarks.len(), 1);
        assert_eq!(h.state().session.active().unwrap().doc.bookmarks[0].name, "Bookmark 1");
        no_idle_replay(&mut h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().session.active().unwrap().doc.bookmarks[1].page, 2);
    }

    #[test]
    fn ui223_interactive_article_create_add_independent_export_and_delete_undo() {
        let mut app = app();
        let a = frame_item(&mut app, 72);
        let b = frame_item(&mut app, 180);
        app.run("selection.set", json!({"ids": [a.0]})).unwrap();
        let mut h = harness(app, articles);
        let steps = undo(h.state());
        let new = sdk_button(&h, "New Article from Selection");
        click_rect(&mut h, new.rect);
        last(h.state(), "article.new", json!({}));
        assert_eq!(h.state().session.active().unwrap().doc.articles[0].items, vec![a]);
        assert_eq!(undo(h.state()), steps + 1);
        h.state_mut().run("selection.set", json!({"ids": [b.0]})).unwrap();
        idle(&mut h, 2);
        click(&mut h, "Add");
        last(h.state(), "article.add", json!({"name": "Article 1"}));
        assert_eq!(h.state().session.active().unwrap().doc.articles[0].items, vec![a, b]);
        no_idle_replay(&mut h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().session.active().unwrap().doc.articles[0].items, vec![a]);
        click(&mut h, "New Article from Selection");
        let export = export_checkbox(&h, "Article 2");
        let steps = undo(h.state());
        click_rect(&mut h, export.rect);
        last(h.state(), "article.options", json!({"name": "Article 2", "export": false}));
        let doc = &h.state().session.active().unwrap().doc;
        assert!(doc.articles[0].export);
        assert!(!doc.articles[1].export);
        assert_eq!(doc.articles[1].items, vec![b]);
        assert_eq!(undo(h.state()), steps + 1);
        no_idle_replay(&mut h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert!(h.state().session.active().unwrap().doc.articles[1].export);
        idle(&mut h, 2);
        let rect = h.get_all_by_label("Delete").nth(1).unwrap().rect();
        click_rect(&mut h, rect);
        last(h.state(), "article.delete", json!({"name": "Article 2"}));
        assert_eq!(h.state().session.active().unwrap().doc.articles.len(), 1);
        assert_eq!(h.state().session.active().unwrap().doc.articles[0].name, "Article 1");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().session.active().unwrap().doc.articles[1].name, "Article 2");
    }

    #[test]
    fn ui223_interactive_article_natural_tab_space_toggles_once_and_selection_guards() {
        let mut h = harness(app(), articles);
        let new = sdk_button(&h, "New Article from Selection");
        assert!(new.facts.as_ref().unwrap().disabled);
        let steps = undo(h.state());
        let journal = h.state().session.journal.clone();
        click_rect(&mut h, new.rect);
        assert_eq!(undo(h.state()), steps);
        assert_eq!(h.state().session.journal, journal);
        frame_item(h.state_mut(), 72);
        idle(&mut h, 2);
        click(&mut h, "New Article from Selection");
        let export = export_checkbox(&h, "Article 1");
        for _ in 0..8 {
            key(&mut h, Key::Tab);
            if h.ctx.memory(|m| m.focused()) == Some(export.id) {
                break;
            }
        }
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(export.id), "Tab naturally reaches the installed Checkbox");
        let steps = undo(h.state());
        let commands = count(h.state(), "article.options");
        key(&mut h, Key::Space);
        assert!(!h.state().session.active().unwrap().doc.articles[0].export);
        assert_eq!(undo(h.state()), steps + 1);
        assert_eq!(count(h.state(), "article.options"), commands + 1);
        no_idle_replay(&mut h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert!(h.state().session.active().unwrap().doc.articles[0].export);
        h.state_mut().run("selection.set", json!({"ids": []})).unwrap();
        idle(&mut h, 2);
        let steps = undo(h.state());
        let journal = h.state().session.journal.clone();
        click(&mut h, "Add");
        assert_eq!(undo(h.state()), steps);
        assert_eq!(h.state().session.journal, journal);
    }

    #[test]
    fn ui223_interactive_new_document_does_not_reuse_previous_article_toggle_state() {
        let mut app = app();
        frame_item(&mut app, 72);
        let mut h = harness(app, articles);
        click(&mut h, "New Article from Selection");
        let export = export_checkbox(&h, "Article 1");
        click_rect(&mut h, export.rect);
        let first_uid = h.state().session.active().unwrap().uid;
        h.state_mut().run("file.new", json!({"title": "Other document"})).unwrap();
        frame_item(h.state_mut(), 72);
        idle(&mut h, 2);
        click(&mut h, "New Article from Selection");
        let second_uid = h.state().session.active().unwrap().uid;
        assert_ne!(first_uid, second_uid);
        assert!(h.state().session.active().unwrap().doc.articles[0].export);
        assert!(!h.state().session.documents().iter().find(|d| d.uid == first_uid).unwrap().doc.articles[0].export);
        no_idle_replay(&mut h);
    }

    #[test]
    fn ui223_interactive_localized_bookmark_action_keeps_command_and_page_base() {
        for language in ["fr", "ar"] {
            let mut app = app();
            app.ui.language = language.into();
            let label = crate::i18n::tr(language, "New Bookmark for This Page").to_owned();
            let mut h = harness(app, bookmarks);
            let page = crate::canvas::current_page(h.state()).unwrap_or(0);
            let new = sdk_button(&h, &label);
            click_rect(&mut h, new.rect);
            last(h.state(), "bookmark.add", json!({"page": page + 1}));
            assert_eq!(h.state().session.active().unwrap().doc.bookmarks[0].page, page);
            no_idle_replay(&mut h);
        }
    }

    fn compact_row_button(h: &Harness<'_, DesignApp>, row: &str, caption: &str, standard: &str) -> craft_ui_widgets::runtime::inspect::Element {
        let y = h.get_by_label(row).rect().center().y;
        let record = craft_ui_widgets::runtime::inspect::recorded(&h.ctx, region()).unwrap();
        let button = record
            .elements
            .iter()
            .find(|element| {
                element.component == "Button"
                    && element.part.is_none()
                    && element.rect.y_range().contains(y)
                    && element.facts.as_ref().and_then(|facts| facts.name.as_deref()) == Some(caption)
            })
            .unwrap_or_else(|| panic!("the actual SDK {caption} for row {row} must be present"))
            .clone();
        let facts = button.facts.as_ref().unwrap();
        assert_eq!(facts.role, "Button");
        let standard = sdk_button(h, standard);
        assert!(button.rect.height() < standard.rect.height(), "the production compact action uses Sm, not the default Md role");
        let parent: egui::Rect = h.ctx.data(|data| data.get_temp(region().with("actual_parent"))).unwrap();
        assert!(parent.contains_rect(button.rect), "compact action must fit its actual panel parent: {:?} in {parent:?}", button.rect);
        assert!(button.rect.contains_rect(button.content));
        if !facts.disabled {
            assert!(record.hits.iter().any(|hit| hit.owner == button.id && hit.part.is_none()), "the enabled SDK component must own a real hit area");
        }
        button
    }

    fn compact_pointer(h: &mut Harness<'_, DesignApp>, rect: egui::Rect, pressed: bool) {
        let pos = rect.center();
        input(h, Some(Event::PointerMoved(pos)));
        input(h, Some(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }));
        idle(h, 2);
    }

    #[test]
    fn future_compact_hyperlink_delete_rejects_other_document_and_recreated_epoch() {
        for preserve_uid in [false, true] {
            let mut app = app();
            frame_item(&mut app, 72);
            let made = app.run("hyperlink.create", json!({"url": "https://example.com/target", "name": "Target"})).unwrap();
            let target = made["ids"][0].as_u64().unwrap();
            let mut h = harness(app, hyperlinks);
            let original = compact_row_button(&h, "Target", "Delete", "New");
            let before = h.state().session.active().unwrap();
            let original_document = (before.uid, before.identity_epoch);
            let document = (*before.doc).clone();
            compact_pointer(&mut h, original.rect, true);
            // In-memory host fixture: a new DocState preserves all item/hyperlink ids. With
            // preserve_uid it models Revert's documented uid retention and fresh epoch, without disk IO.
            let mut replacement = designcraft_engine::DocState::new(document, None);
            if preserve_uid {
                replacement.uid = original_document.0;
                *h.state_mut().session.active_mut().unwrap() = replacement;
            } else {
                h.state_mut().session.add_document(replacement);
            }
            h.state_mut().after_engine();
            idle(&mut h, 2);
            let current = h.state().session.active().unwrap();
            assert_eq!(current.uid == original_document.0, preserve_uid);
            assert_ne!(current.identity_epoch, original_document.1);
            assert_eq!(current.doc.hyperlinks[0].id, target, "the numeric target is deliberately reused");
            let replacement = compact_row_button(&h, "Target", "Delete", "New");
            assert_ne!(original.id, replacement.id, "UID and epoch bind the held SDK action");
            assert_eq!(original.rect, replacement.rect, "the stale release still lands over the new control, not empty space");
            let journal = h.state().session.journal.clone();
            let steps = undo(h.state());
            compact_pointer(&mut h, replacement.rect, false);
            assert_eq!(h.state().session.journal, journal, "a held action cannot migrate into another document state");
            assert_eq!(undo(h.state()), steps);
            assert_eq!(h.state().session.active().unwrap().doc.hyperlinks.len(), 1);
            // Positive control: a fresh real click invokes this target's real callback exactly once.
            click_rect(&mut h, replacement.rect);
            last(h.state(), "hyperlink.delete", json!({"id": target}));
            assert!(h.state().session.active().unwrap().doc.hyperlinks.is_empty());
            assert_eq!(undo(h.state()), steps + 1);
            no_idle_replay(&mut h);
            h.state_mut().run("edit.undo", json!({})).unwrap();
            assert_eq!(h.state().session.active().unwrap().doc.hyperlinks[0].id, target);
        }
    }

    #[test]
    fn future_compact_bookmark_delete_rejects_reindexed_target_and_keeps_current_index_policy() {
        let mut app = app();
        for (name, page) in [("First", 1), ("Held", 2), ("Replacement", 3)] {
            app.run("bookmark.add", json!({"name": name, "page": page})).unwrap();
        }
        let mut h = harness(app, bookmarks);
        let held = compact_row_button(&h, "Held", "Delete", "New Bookmark for This Page");
        let before = h.state().session.active().unwrap();
        let identity = (before.uid, before.identity_epoch);
        compact_pointer(&mut h, held.rect, true);
        // Another host action removes the earlier row while the SDK press is held.
        h.state_mut().run("bookmark.delete", json!({"index": 0})).unwrap();
        idle(&mut h, 2);
        let current = h.state().session.active().unwrap();
        assert_eq!((current.uid, current.identity_epoch), identity, "only row identity changed");
        let replacement = compact_row_button(&h, "Replacement", "Delete", "New Bookmark for This Page");
        assert_ne!(held.id, replacement.id, "the same displayed index now names a different bookmark");
        assert_eq!(held.rect, replacement.rect);
        let journal = h.state().session.journal.clone();
        let steps = undo(h.state());
        compact_pointer(&mut h, replacement.rect, false);
        assert_eq!(h.state().session.journal, journal);
        assert_eq!(h.state().session.active().unwrap().doc.bookmarks.len(), 2);
        click_rect(&mut h, replacement.rect);
        last(h.state(), "bookmark.delete", json!({"index": 1}));
        assert_eq!(h.state().session.active().unwrap().doc.bookmarks[0].name, "Held");
        assert_eq!(h.state().session.active().unwrap().doc.bookmarks.len(), 1);
        assert_eq!(undo(h.state()), steps + 1);
        no_idle_replay(&mut h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().session.active().unwrap().doc.bookmarks[1].name, "Replacement");
    }

    #[test]
    fn future_compact_article_add_keyboard_disabled_guard_and_name_delete_use_sdk() {
        let mut app = app();
        let a = frame_item(&mut app, 72);
        let b = frame_item(&mut app, 180);
        let c = frame_item(&mut app, 288);
        app.run("article.new", json!({"name": "Main", "ids": [a.0]})).unwrap();
        app.run("article.new", json!({"name": "Sidebar", "ids": [b.0]})).unwrap();
        app.run("selection.set", json!({"ids": [c.0]})).unwrap();
        let mut h = harness(app, articles);
        // The real Article export checkboxes retain compact paint but must have useful,
        // distinguishable names in the actual AccessKit tree, not just descriptions.
        let _ = h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Include when exporting: Main");
        let _ = h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Include when exporting: Sidebar");
        let add = compact_row_button(&h, "Main", "Add", "New Article from Selection");
        assert!(!add.facts.as_ref().unwrap().disabled);
        for _ in 0..8 {
            key(&mut h, Key::Tab);
            if h.ctx.memory(|memory| memory.focused()) == Some(add.id) {
                break;
            }
        }
        assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(add.id), "Tab naturally reaches the actual compact Add");
        let steps = undo(h.state());
        let commands = count(h.state(), "article.add");
        key(&mut h, Key::Enter);
        last(h.state(), "article.add", json!({"name": "Main"}));
        assert_eq!(h.state().session.active().unwrap().doc.articles[0].items, vec![a, c]);
        assert_eq!(h.state().session.active().unwrap().doc.articles[1].items, vec![b]);
        assert_eq!(undo(h.state()), steps + 1);
        assert_eq!(count(h.state(), "article.add"), commands + 1);
        no_idle_replay(&mut h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().session.active().unwrap().doc.articles[0].items, vec![a]);
        h.state_mut().run("selection.set", json!({"ids": []})).unwrap();
        idle(&mut h, 2);
        let disabled = compact_row_button(&h, "Main", "Add", "New Article from Selection");
        assert!(disabled.facts.as_ref().unwrap().disabled);
        let steps = undo(h.state());
        let journal = h.state().session.journal.clone();
        click_rect(&mut h, disabled.rect);
        assert_eq!(undo(h.state()), steps);
        assert_eq!(h.state().session.journal, journal);
        let delete = compact_row_button(&h, "Sidebar", "Delete", "New Article from Selection");
        assert!(!delete.facts.as_ref().unwrap().disabled, "deletion is independent of frame selection");
        click_rect(&mut h, delete.rect);
        last(h.state(), "article.delete", json!({"name": "Sidebar"}));
        assert_eq!(h.state().session.active().unwrap().doc.articles.len(), 1);
        assert_eq!(h.state().session.active().unwrap().doc.articles[0].name, "Main");
        assert_eq!(undo(h.state()), steps + 1);
        no_idle_replay(&mut h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().session.active().unwrap().doc.articles[1].name, "Sidebar");
    }

    #[test]
    fn public_control_size_reaches_existing_component_builders() {
        use craft_theme::ControlSize;
        use craft_ui_widgets::buttons::Button;
        use craft_ui_widgets::choice::Checkbox;
        use craft_ui_widgets::contract::{Bind, Props as _};
        use craft_ui_widgets::style::Variant;
        use craft_ui_widgets::text::TextField;

        // Both named roles must be the exact enum already accepted by Props::size, not a copy.
        let _small = Button::new("Small toolbar action").painted("+").variant(Variant::GHOST).size(ControlSize::Sm);
        let _standard = Button::new("Standard action").size(ControlSize::Md);
        let _check = Checkbox::new(Bind::given(false)).size(ControlSize::Sm);
        let mut name = String::new();
        let _field = TextField::new("Name", Bind::bound(&mut name)).size(ControlSize::Md);
    }
}

#[cfg(test)]
mod ui223_object_states_forms_tests {
    use super::*;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded, record};
    use designcraft_doc::{ButtonAction, ButtonEvent, FieldKind, FormField, ItemId, Zoom};
    use egui::{Event, Key, Modifiers, PointerButton};
    use egui_kittest::{Harness, kittest::Queryable};
    use std::collections::HashSet;
    use std::sync::Arc;

    struct Window {
        app: DesignApp,
        panel: fn(&mut DesignApp, &mut egui::Ui),
        controls: Option<Arc<Recorded>>,
        parent: egui::Rect,
        enabled: bool,
        measuring: bool,
    }
    fn app() -> DesignApp {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"title": "Interactive workflow", "pages": 3})).unwrap();
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::pos2(500.0, 0.0), egui::vec2(500.0, 700.0)));
        app
    }
    fn item(app: &mut DesignApp, x: i32) -> ItemId {
        ItemId(app.run("frame.create", json!({"rect": [x, 72, x + 60, 132]})).unwrap()["id"].as_u64().unwrap())
    }
    fn select(app: &mut DesignApp, ids: &[ItemId]) {
        app.run("selection.set", json!({"ids": ids.iter().map(|id| id.0).collect::<Vec<_>>()})).unwrap();
    }
    fn fixture(mut app: DesignApp, panel: fn(&mut DesignApp, &mut egui::Ui)) -> Harness<'static, Window> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(320.0, 720.0)).build_ui_state(
            move |ui, state: &mut Window| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), "");
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                state.parent = ui.max_rect();
                ui.add_enabled_ui(state.enabled, |ui| {
                    let ctx = ui.ctx().clone();
                    let mut render = |ui: &mut egui::Ui| {
                        state.controls = record(ui, egui::Id::NULL.with("object-states-forms"), |ui| (state.panel)(&mut state.app, ui)).1;
                    };
                    if state.measuring {
                        // A host measures a panel's content in an invisible sizing pass, as the framework's own hosts
                        // (testing::layout::body) do.
                        let sizing = egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap()).sizing_pass().invisible();
                        craft_ui_widgets::runtime::measure::run(&ctx, || ui.scope_builder(sizing, |ui| render(ui)));
                    } else {
                        render(ui);
                    }
                });
            },
            Window { app, panel, controls: None, parent: egui::Rect::NOTHING, enabled: true, measuring: false },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }
    fn step(h: &mut Harness<'_, Window>) {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn event(h: &mut Harness<'_, Window>, event: Event) {
        h.input_mut().events.push(event);
        step(h);
    }
    fn idle(h: &mut Harness<'_, Window>, n: usize) {
        for _ in 0..n {
            step(h);
        }
    }
    fn key_mod(h: &mut Harness<'_, Window>, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
        }
        event(h, Event::ModifiersChanged(Modifiers::NONE));
        idle(h, 2);
    }
    fn key(h: &mut Harness<'_, Window>, key: Key) {
        key_mod(h, key, Modifiers::NONE);
    }
    fn pointer(h: &mut Harness<'_, Window>, rect: egui::Rect, pressed: bool) {
        let pos = rect.center();
        event(h, Event::PointerMoved(pos));
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        idle(h, 2);
    }
    fn click_rect(h: &mut Harness<'_, Window>, rect: egui::Rect) {
        pointer(h, rect, true);
        pointer(h, rect, false);
    }
    fn node(h: &Harness<'_, Window>, component: &str, name: &str) -> Element {
        let matches: Vec<_> = h
            .state()
            .controls
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .filter(|e| e.part.is_none() && e.component == component && e.facts.as_ref().and_then(|f| f.name.as_deref()) == Some(name))
            .cloned()
            .collect();
        assert_eq!(matches.len(), 1, "exactly one actual {component} named {name:?}");
        matches[0].clone()
    }
    fn click(h: &mut Harness<'_, Window>, name: &str) {
        // Full-name lookup is intentionally unique; never select a same-label sibling by index.
        let rect = h.get_by_label(name).rect();
        click_rect(h, rect);
    }
    fn choose(h: &mut Harness<'_, Window>, name: &str, value: &str) {
        click(h, name);
        click(h, value);
    }
    fn type_text(h: &mut Harness<'_, Window>, name: &str, value: &str) {
        let rect = h.get_by_role_and_label(egui::accesskit::Role::TextInput, name).rect();
        click_rect(h, rect);
        key_mod(h, Key::A, Modifiers::COMMAND);
        event(h, Event::Text(value.to_owned()));
        idle(h, 2);
    }
    fn commit(h: &mut Harness<'_, Window>, name: &str, value: &str) {
        type_text(h, name, value);
        key(h, Key::Tab);
    }
    fn tab_to(h: &mut Harness<'_, Window>, id: egui::Id) {
        let mut seen = HashSet::new();
        loop {
            let focused = h.ctx.memory(|memory| memory.focused());
            if focused == Some(id) {
                return;
            }
            assert!(seen.insert(focused), "natural Tab must reach {id:?}");
            key(h, Key::Tab);
        }
    }
    fn undo(h: &Harness<'_, Window>) -> usize {
        h.state().app.session.active().unwrap().history.undo.len()
    }
    fn journal(h: &Harness<'_, Window>) -> Vec<(String, Value)> {
        h.state().app.session.journal.clone()
    }
    fn last(h: &Harness<'_, Window>, command: &str, params: Value) {
        assert_eq!(h.state().app.session.journal.last(), Some(&(command.to_owned(), params)));
    }
    fn field(h: &Harness<'_, Window>, id: ItemId) -> FormField {
        h.state().app.session.active().unwrap().doc.item(id).unwrap().form_field.clone().unwrap()
    }
    fn action(h: &Harness<'_, Window>, id: ItemId) -> Option<ButtonAction> {
        let button = h.state().app.session.active().unwrap().doc.item(id).unwrap().button.clone()?;
        button.actions(ButtonEvent::ReleaseOrTap).first().map(|a| a.action.clone())
    }
    fn actions_of(h: &Harness<'_, Window>, id: ItemId) -> Vec<ButtonAction> {
        let button = h.state().app.session.active().unwrap().doc.item(id).unwrap().button.clone().unwrap_or_default();
        button.actions(ButtonEvent::ReleaseOrTap).iter().map(|a| a.action.clone()).collect()
    }
    fn no_replay(h: &mut Harness<'_, Window>) {
        let before = (journal(h), undo(h));
        idle(h, 4);
        assert_eq!((journal(h), undo(h)), before);
    }
    fn prepared_form(kind: &str) -> (DesignApp, ItemId) {
        let mut app = app();
        let id = item(&mut app, 72);
        select(&mut app, &[id]);
        app.run("form.set", json!({"kind": kind, "name": "Original", "value": "Initial", "options": ["A", "B"]})).unwrap();
        (app, id)
    }

    #[test]
    fn ui223_states_selected_objects_create_real_parent_show_release_and_undo() {
        let mut app = app();
        let a = item(&mut app, 72);
        let b = item(&mut app, 172);
        select(&mut app, &[a, b]);
        let mut h = fixture(app, states);
        let before = undo(&h);
        let before_journal = journal(&h).len();
        let before_doc = h.state().app.session.active().unwrap().doc.clone();
        let before_selection = h.state().app.session.active().unwrap().selection.clone();
        let create = node(&h, "Button", "Convert Selection to Multi-State Object");
        assert!(h.state().parent.expand(0.5).contains_rect(create.rect));
        click(&mut h, "Convert Selection to Multi-State Object");
        last(&h, "states.create", json!({}));
        // execute_unguarded makes the nested object.group part of states.create's
        // outer undoable command; record_undo_step explicitly excludes nested steps.
        assert_eq!(undo(&h), before + 1, "one public command is one atomic Undo step");
        assert_eq!(
            &journal(&h)[before_journal..],
            &[("object.group".to_owned(), json!({"ids": [a.0, b.0]})), ("states.create".to_owned(), json!({})),],
            "atomic history must not suppress either actual domain command"
        );
        let gid = h.state().app.session.active().unwrap().selection.items[0];
        let group = h.state().app.session.active().unwrap().doc.item(gid).unwrap();
        assert_eq!(group.children().iter().map(|c| c.id).collect::<Vec<_>>(), vec![a, b]);
        assert_eq!(group.states, vec!["State 1", "State 2"]);
        assert_eq!(group.active_state, 0);
        let created_doc = h.state().app.session.active().unwrap().doc.clone();
        let created_selection = h.state().app.session.active().unwrap().selection.clone();
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 3);
        assert_eq!(undo(&h), before);
        assert_eq!(
            serde_json::to_value(h.state().app.session.active().unwrap().doc.as_ref()).unwrap(),
            serde_json::to_value(before_doc.as_ref()).unwrap(),
            "one Undo restores both original top-level objects, not an intermediate plain group"
        );
        assert_eq!(h.state().app.session.active().unwrap().selection, before_selection);
        assert!(h.state().app.session.active().unwrap().doc.item(gid).is_none());
        h.state_mut().app.run("edit.redo", json!({})).unwrap();
        idle(&mut h, 3);
        assert_eq!(undo(&h), before + 1);
        assert_eq!(
            serde_json::to_value(h.state().app.session.active().unwrap().doc.as_ref()).unwrap(),
            serde_json::to_value(created_doc.as_ref()).unwrap(),
            "one Redo restores the actual group and all state metadata together"
        );
        assert_eq!(h.state().app.session.active().unwrap().selection, created_selection);
        let parent = node(&h, "RadioGroup", "Object States");
        let second = node(&h, "Radio", "Object States: State 2 (2)");
        assert!(second.depth > parent.depth);
        assert_eq!(second.facts.as_ref().unwrap().role, "RadioButton");
        let _ = h.get_by_role_and_label(egui::accesskit::Role::RadioGroup, "Object States");
        let _ = h.get_by_role_and_label(egui::accesskit::Role::RadioButton, "Object States: State 2 (2)");
        click(&mut h, "Object States: State 2 (2)");
        last(&h, "states.show", json!({"index": 1}));
        assert_eq!(h.state().app.session.active().unwrap().doc.item(gid).unwrap().active_state, 1);
        let before_release = undo(&h);
        click(&mut h, "Release to Objects");
        last(&h, "states.release", json!({}));
        assert_eq!(undo(&h), before_release + 1);
        assert!(h.state().app.session.active().unwrap().doc.item(gid).unwrap().states.is_empty());
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 3);
        let restored = h.state().app.session.active().unwrap().doc.item(gid).unwrap();
        assert_eq!(restored.states.len(), 2);
        assert_eq!(restored.active_state, 1);
        assert_eq!(restored.children().len(), 2);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_states_existing_group_natural_tab_arrow_space_and_single_edit() {
        fn radio_focused(h: &Harness<'_, Window>, target: &Element) -> bool {
            use egui_kittest::kittest::NodeT as _;

            assert_eq!(target.component, "Radio");
            assert!(target.part.is_none());
            let facts = target.facts.as_ref().expect("actual radio has access facts");
            let name = facts.name.as_deref().expect("actual radio has its full name");
            assert!(!facts.disabled, "natural keyboard target must be enabled");
            assert_eq!(node(h, "Radio", name).id, target.id, "the actual target radio remains current");
            let radio = h.get_by_role_and_label(egui::accesskit::Role::RadioButton, name);
            let access = radio.accesskit_node();
            assert!(!access.is_disabled(), "the actual RadioButton must be enabled");
            access.is_focused()
        }
        fn tab_to_radio(h: &mut Harness<'_, Window>, target: &Element) {
            use egui_kittest::kittest::NodeT as _;

            // Native focus belongs to the arena root; AX reports its actual focused member.
            // Read that output, never request focus or replace the natural Tab input.
            let mut seen = HashSet::new();
            loop {
                if radio_focused(h, target) {
                    return;
                }
                let root = h.queryable_node();
                let focused: Vec<_> = std::iter::once(root)
                    .chain(root.children_recursive())
                    .filter_map(|node| {
                        let access = node.accesskit_node();
                        access.is_focused().then(|| format!("{:?}", access.id()))
                    })
                    .collect();
                assert!(
                    seen.insert(focused.clone()),
                    "natural Tab must reach the actual target RadioButton {:?}; repeated AX focus {focused:?}",
                    target.id
                );
                key(h, Key::Tab);
            }
        }
        let mut app = app();
        let a = item(&mut app, 72);
        let b = item(&mut app, 172);
        select(&mut app, &[a, b]);
        let gid = ItemId(app.run("object.group", json!({})).unwrap()["id"].as_u64().unwrap());
        let mut h = fixture(app, states);
        let before = undo(&h);
        click(&mut h, "Convert Selection to Multi-State Object");
        assert_eq!(undo(&h), before + 1);
        let first = node(&h, "Radio", "Object States: State 1 (1)");
        tab_to_radio(&mut h, &first);
        let before = (journal(&h), undo(&h));
        key(&mut h, Key::ArrowDown);
        let second = node(&h, "Radio", "Object States: State 2 (2)");
        assert!(radio_focused(&h, &second), "natural ArrowDown must focus the actual second RadioButton");
        assert_eq!((journal(&h), undo(&h)), before, "roving focus is not an engine edit");
        key(&mut h, Key::Space);
        last(&h, "states.show", json!({"index": 1}));
        assert_eq!(h.state().app.session.active().unwrap().doc.item(gid).unwrap().active_state, 1);
        assert_eq!(undo(&h), before.1 + 1);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_states_empty_selection_disabled_and_single_object_refusal_are_retained() {
        let mut app = app();
        select(&mut app, &[]);
        let mut h = fixture(app, states);
        let create = node(&h, "Button", "Convert Selection to Multi-State Object");
        assert!(create.facts.unwrap().disabled);
        let before = (journal(&h), undo(&h));
        click_rect(&mut h, create.rect);
        assert_eq!((journal(&h), undo(&h)), before);
        let id = item(&mut h.state_mut().app, 72);
        select(&mut h.state_mut().app, &[id]);
        idle(&mut h, 3);
        let create = node(&h, "Button", "Convert Selection to Multi-State Object");
        assert!(!create.facts.unwrap().disabled, "n > 0 eligibility is unchanged");
        let before = (journal(&h), undo(&h));
        click(&mut h, "Convert Selection to Multi-State Object");
        assert_eq!((journal(&h), undo(&h)), before);
        assert!(h.state().app.ui.status.contains("select two or more"));
        assert!(h.state().app.session.active().unwrap().doc.item(id).unwrap().states.is_empty());
        no_replay(&mut h);
    }

    #[test]
    fn ui223_buttons_all_actions_default_url_page_domain_and_full_selection_payloads() {
        fn observe(h: &Harness<'_, Window>, phase: &str, events: &[Event]) {
            use egui_kittest::kittest::{NodeT as _, Queryable as _};
            let native_focus = h.ctx.memory(|memory| memory.focused());
            let observed: Vec<_> = {
                let root = h.queryable_node();
                std::iter::once(root)
                    .chain(root.children_recursive())
                    .filter_map(|node| {
                        let access = node.accesskit_node();
                        let label = access.label();
                        (access.is_focused() || label.as_deref() == Some("Button target page")).then(|| {
                            (access.id(), access.role(), label, access.value(), access.numeric_value(), access.is_focused(), access.is_disabled())
                        })
                    })
                    .collect()
            };
            let app = &h.state().app;
            let context = app.session.active().map(|doc| {
                (
                    doc.uid,
                    doc.identity_epoch,
                    doc.history.undo.len(),
                    doc.selection.items.clone(),
                    doc.selection.items.iter().map(|id| doc.doc.item(*id).map(|item| item.button.clone())).collect::<Vec<_>>(),
                )
            });
            eprintln!(
                "STATES-PAGE-READONLY phase={phase} events={events:?} native_focus={native_focus:?} ax={observed:?} context={context:?} journal_len={} last={:?}",
                app.session.journal.len(),
                app.session.journal.last()
            );
        }
        fn step(h: &mut Harness<'_, Window>) {
            let mut raw = std::mem::take(h.input_mut());
            observe(h, "before-hook", &raw.events);
            let ctx = h.ctx.clone();
            h.state_mut().app.raw_input_hook(&ctx, &mut raw);
            observe(h, "after-hook", &raw.events);
            *h.input_mut() = raw;
            h.step();
            observe(h, "after-step", &[]);
        }
        fn event(h: &mut Harness<'_, Window>, event: Event) {
            h.input_mut().events.push(event);
            step(h);
        }
        fn idle(h: &mut Harness<'_, Window>, n: usize) {
            for _ in 0..n {
                step(h);
            }
        }
        fn key_mod(h: &mut Harness<'_, Window>, key: Key, modifiers: Modifiers) {
            for pressed in [true, false] {
                event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
            }
            event(h, Event::ModifiersChanged(Modifiers::NONE));
            idle(h, 2);
        }
        fn key(h: &mut Harness<'_, Window>, key: Key) {
            key_mod(h, key, Modifiers::NONE);
        }
        fn click_rect(h: &mut Harness<'_, Window>, rect: egui::Rect) {
            let pos = rect.center();
            event(h, Event::PointerMoved(pos));
            event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
            let pressed_at = h.ctx.input(|i| i.time);
            event(h, Event::PointerMoved(pos));
            event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
            let held_for = h.ctx.input(|i| i.time) - pressed_at;
            let native_limit = h.ctx.options(|o| o.input_options.max_click_duration);
            assert!(held_for > 0.0 && held_for <= native_limit, "the real page gesture must remain a click: {held_for}s > {native_limit}s");
            assert!(h.ctx.input(|i| i.pointer.any_click()), "the native page editor must receive a real click before keyboard input");
            idle(h, 2);
        }
        let mut app = app();
        let a = item(&mut app, 72);
        let b = item(&mut app, 172);
        select(&mut app, &[a, b]);
        let mut h = fixture(app, buttons);
        for (caption, action_name) in [
            ("Go To Next Page", "nextPage"),
            ("Go To Previous Page", "previousPage"),
            ("Go To First Page", "firstPage"),
            ("Go To Last Page", "lastPage"),
            ("Go To Page", "page"),
        ] {
            let before = undo(&h);
            choose(&mut h, "Add Action", caption);
            let mut params = json!({"event": "releaseOrTap", "action": action_name});
            if action_name == "page" {
                params["page"] = json!(0);
            }
            last(&h, "button.addAction", params);
            assert_eq!(undo(&h), before + 1);
            assert_eq!(actions_of(&h, a), actions_of(&h, b), "the same action goes on every selected object");
            no_replay(&mut h);
        }
        let page = h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Button target page").rect();
        click_rect(&mut h, page);
        key_mod(&mut h, Key::A, Modifiers::COMMAND);
        event(&mut h, Event::Text("3".to_owned()));
        key(&mut h, Key::Enter);
        last(
            &h,
            "button.editAction",
            json!({"ids": [a.0, b.0], "event": "releaseOrTap", "index": 4, "action": "page", "page": 2, "zoom": "inherit"}),
        );
        assert_eq!(actions_of(&h, a).last(), Some(&ButtonAction::GoToPage { page: 2, zoom: Zoom::Inherit }));
        assert_eq!(actions_of(&h, a), actions_of(&h, b), "an edit changes every selected object that holds the list");
        choose(&mut h, "Add Action", "Go To URL");
        last(&h, "button.addAction", json!({"event": "releaseOrTap", "action": "url", "url": "https://"}));
        assert_eq!(actions_of(&h, b).last(), Some(&ButtonAction::GoToUrl { url: "https://".to_owned() }));
        let before = undo(&h);
        click(&mut h, "Delete Selected Action");
        last(&h, "button.removeAction", json!({"ids": [a.0, b.0], "event": "releaseOrTap", "index": 5}));
        assert_eq!(undo(&h), before + 1);
        assert_eq!(actions_of(&h, a).len(), 5);
        assert_eq!(actions_of(&h, a), actions_of(&h, b), "a delete changes every selected object that holds the list");
        no_replay(&mut h);
    }

    #[test]
    fn ui223_buttons_zoom_select_natural_keyboard_escape_and_commit_do_not_preview_engine_edits() {
        let mut app = app();
        let id = item(&mut app, 72);
        select(&mut app, &[id]);
        app.run("button.set", json!({"action": "page", "page": 0})).unwrap();
        let mut h = fixture(app, buttons);
        let zoom = node(&h, "Select", "Zoom");
        assert_eq!(zoom.facts.as_ref().unwrap().role, "ComboBox");
        tab_to(&mut h, zoom.id);
        let before = (journal(&h), undo(&h));
        key(&mut h, Key::Space);
        key(&mut h, Key::ArrowDown);
        assert_eq!((journal(&h), undo(&h)), before);
        key(&mut h, Key::Escape);
        assert_eq!((journal(&h), undo(&h)), before);
        key(&mut h, Key::Space);
        key(&mut h, Key::Home);
        key(&mut h, Key::ArrowDown);
        key(&mut h, Key::Enter);
        last(&h, "button.editAction", json!({"id": id.0, "event": "releaseOrTap", "index": 0, "action": "page", "page": 0, "zoom": "fitPage"}));
        assert_eq!(undo(&h), before.1 + 1);
        assert_eq!(action(&h, id), Some(ButtonAction::GoToPage { page: 0, zoom: Zoom::FitPage }));
        no_replay(&mut h);
    }

    #[test]
    fn ui223_buttons_url_lost_focus_refusal_correction_escape_and_undo_preserve_draft_semantics() {
        let mut app = app();
        let id = item(&mut app, 72);
        select(&mut app, &[id]);
        app.run("button.set", json!({"action": "url", "url": "https://example.com/original"})).unwrap();
        let mut h = fixture(app, buttons);
        let before = (journal(&h), undo(&h));
        type_text(&mut h, "Button URL", "javascript:alert(1)");
        assert_eq!((journal(&h), undo(&h)), before);
        key(&mut h, Key::Tab);
        assert_eq!((journal(&h), undo(&h)), before);
        assert_eq!(action(&h, id), Some(ButtonAction::GoToUrl { url: "https://example.com/original".into() }));
        assert!(h.state().app.ui.status.contains("http://"));
        no_replay(&mut h);
        type_text(&mut h, "Button URL", "https://example.com/corrected?q=a%20b#part");
        key(&mut h, Key::Escape);
        last(
            &h,
            "button.editAction",
            json!({"id": id.0, "event": "releaseOrTap", "index": 0, "action": "url", "url": "https://example.com/corrected?q=a%20b#part"}),
        );
        assert_eq!(undo(&h), before.1 + 1, "Escape ends the old TextEdit draft; it is not a document rollback");
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 3);
        assert_eq!(action(&h, id), Some(ButtonAction::GoToUrl { url: "https://example.com/original".into() }));
        assert_eq!(node(&h, "TextField", "Button URL").facts.unwrap().value.as_deref(), Some("https://example.com/original"));
        no_replay(&mut h);
    }

    #[test]
    fn ui223_forms_every_kind_set_clear_and_unique_full_names_keep_all_selected_targets() {
        let mut app = app();
        let a = item(&mut app, 72);
        let b = item(&mut app, 172);
        select(&mut app, &[a, b]);
        let mut h = fixture(app, buttons);
        for (caption, kind) in [
            ("Text Field", FieldKind::TextField),
            ("Check Box", FieldKind::CheckBox),
            ("Combo Box", FieldKind::ComboBox),
            ("List Box", FieldKind::ListBox),
            ("Signature Field", FieldKind::Signature),
        ] {
            let before = undo(&h);
            choose(&mut h, "Form Field Type", caption);
            last(&h, "form.set", json!({"kind": kind}));
            assert_eq!(field(&h, a).kind, kind);
            assert_eq!(field(&h, b).kind, kind);
            assert_eq!(undo(&h), before + 1);
            assert_ne!(field(&h, a).name, field(&h, b).name, "engine still owns unique default names");
            let name = node(&h, "TextField", "Form field name");
            assert_eq!(name.facts.unwrap().role, "TextInput");
            let _ = h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Required");
            if kind == FieldKind::Signature {
                assert_eq!(h.query_all_by_label("Form field default value").count(), 0);
                assert_eq!(h.query_all_by_label("Form field choices (separated by commas)").count(), 0);
            }
            no_replay(&mut h);
        }
        let before = undo(&h);
        choose(&mut h, "Form Field Type", "Not a form field");
        last(&h, "form.clear", json!({}));
        assert_eq!(undo(&h), before + 1);
        assert!(h.state().app.session.active().unwrap().doc.item(a).unwrap().form_field.is_none());
        assert!(h.state().app.session.active().unwrap().doc.item(b).unwrap().form_field.is_none());
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(field(&h, a).kind, FieldKind::Signature);
    }

    #[test]
    fn ui223_forms_name_default_choices_blur_payload_trim_filter_and_immediate_flags() {
        let (app, id) = prepared_form("comboBox");
        let mut h = fixture(app, buttons);
        let before = undo(&h);
        type_text(&mut h, "Form field name", "Order choice");
        assert_eq!(field(&h, id).name, "Original");
        assert_eq!(undo(&h), before);
        key(&mut h, Key::Tab);
        last(&h, "form.set", json!({"kind": "comboBox", "name": "Order choice", "value": "Initial", "options": ["A", "B"]}));
        assert_eq!(undo(&h), before + 1);
        commit(&mut h, "Form field default value", "Blue");
        assert_eq!(field(&h, id).value, "Blue");
        commit(&mut h, "Form field choices (separated by commas)", " Red, , Blue ,Green, ");
        last(&h, "form.set", json!({"kind": "comboBox", "name": "Order choice", "value": "Blue", "options": ["Red", "Blue", "Green"]}));
        assert_eq!(field(&h, id).options, vec!["Red", "Blue", "Green"]);
        click(&mut h, "Required");
        last(&h, "form.set", json!({"kind": "comboBox", "required": true}));
        assert!(field(&h, id).required);
        choose(&mut h, "Form Field Type", "Text Field");
        click(&mut h, "Multiline");
        last(&h, "form.set", json!({"kind": "textField", "multiline": true}));
        assert!(field(&h, id).multiline);
        choose(&mut h, "Form Field Type", "Check Box");
        click(&mut h, "Checked by default");
        last(&h, "form.set", json!({"kind": "checkBox", "value": ""}));
        assert_eq!(field(&h, id).value, "");
        click(&mut h, "Checked by default");
        last(&h, "form.set", json!({"kind": "checkBox", "value": "On"}));
        assert_eq!(field(&h, id).value, "On");
        no_replay(&mut h);
    }

    #[test]
    fn ui223_forms_target_change_absence_external_source_and_fresh_recovery_cancel_stale_drafts() {
        let (mut app, a) = prepared_form("textField");
        let b = item(&mut app, 172);
        app.run("form.set", json!({"ids": [b.0], "kind": "textField", "name": "Second", "value": "Other"})).unwrap();
        select(&mut app, &[a]);
        let mut h = fixture(app, buttons);
        let original = node(&h, "TextField", "Form field name");
        type_text(&mut h, "Form field name", "Stale");
        select(&mut h.state_mut().app, &[b]);
        idle(&mut h, 3);
        assert_ne!(node(&h, "TextField", "Form field name").id, original.id);
        let before = (journal(&h), undo(&h));
        key(&mut h, Key::Tab);
        assert_eq!((journal(&h), undo(&h)), before);
        assert_eq!(field(&h, a).name, "Original");
        assert_eq!(field(&h, b).name, "Second");
        select(&mut h.state_mut().app, &[]);
        idle(&mut h, 3);
        assert_eq!(h.query_all_by_label("Form field name").count(), 0);
        select(&mut h.state_mut().app, &[a]);
        idle(&mut h, 3);
        assert_eq!(node(&h, "TextField", "Form field name").facts.unwrap().value.as_deref(), Some("Original"));
        type_text(&mut h, "Form field name", "Also stale");
        h.state_mut().app.run("form.set", json!({"kind": "textField", "name": "External"})).unwrap();
        idle(&mut h, 3);
        assert_eq!(node(&h, "TextField", "Form field name").facts.unwrap().value.as_deref(), Some("External"));
        commit(&mut h, "Form field name", "Recovered");
        assert_eq!(field(&h, a).name, "Recovered");
        assert_eq!(field(&h, b).name, "Second");
        no_replay(&mut h);
    }

    #[test]
    fn ui223_forms_replaced_document_and_same_uid_revert_do_not_inherit_pending_edits() {
        for preserve_uid in [false, true] {
            let (app, id) = prepared_form("textField");
            let mut h = fixture(app, buttons);
            let original = node(&h, "TextField", "Form field name");
            type_text(&mut h, "Form field name", "Stale replacement draft");
            let state = h.state().app.session.active().unwrap();
            let identity = (state.uid, state.identity_epoch);
            let document = (*state.doc).clone();
            let mut replacement = designcraft_engine::DocState::new(document, None);
            replacement.selection.items = vec![id];
            if preserve_uid {
                replacement.uid = identity.0;
                *h.state_mut().app.session.active_mut().unwrap() = replacement;
            } else {
                h.state_mut().app.session.add_document(replacement);
            }
            h.state_mut().app.after_engine();
            idle(&mut h, 3);
            let state = h.state().app.session.active().unwrap();
            assert_ne!(state.identity_epoch, identity.1);
            assert_eq!(state.uid == identity.0, preserve_uid);
            assert_ne!(node(&h, "TextField", "Form field name").id, original.id);
            let before = (journal(&h), undo(&h));
            key(&mut h, Key::Tab);
            assert_eq!((journal(&h), undo(&h)), before);
            assert_eq!(field(&h, id).name, "Original");
            commit(&mut h, "Form field name", "Fresh state");
            assert_eq!(field(&h, id).name, "Fresh state");
            no_replay(&mut h);
        }
    }

    #[test]
    fn ui223_states_held_release_and_form_checks_cancel_on_full_target_or_epoch_change() {
        let mut app = app();
        let a = item(&mut app, 72);
        let b = item(&mut app, 172);
        select(&mut app, &[a, b]);
        let gid = ItemId(app.run("states.create", json!({})).unwrap()["id"].as_u64().unwrap());
        let mut h = fixture(app, states);
        let held = node(&h, "Button", "Release to Objects");
        pointer(&mut h, held.rect, true);
        let state = h.state().app.session.active().unwrap();
        let mut replacement = designcraft_engine::DocState::new((*state.doc).clone(), None);
        replacement.uid = state.uid;
        replacement.selection.items = vec![gid];
        *h.state_mut().app.session.active_mut().unwrap() = replacement;
        h.state_mut().app.after_engine();
        idle(&mut h, 2);
        let fresh = node(&h, "Button", "Release to Objects");
        assert_ne!(held.id, fresh.id);
        let before = (journal(&h), undo(&h));
        pointer(&mut h, fresh.rect, false);
        assert_eq!((journal(&h), undo(&h)), before);
        assert_eq!(h.state().app.session.active().unwrap().doc.item(gid).unwrap().states.len(), 2);
        click(&mut h, "Release to Objects");
        last(&h, "states.release", json!({}));
        no_replay(&mut h);
        let (mut app, a) = prepared_form("textField");
        let b = item(&mut app, 172);
        select(&mut app, &[a]);
        let mut h = fixture(app, buttons);
        let held = node(&h, "Checkbox", "Required");
        pointer(&mut h, held.rect, true);
        select(&mut h.state_mut().app, &[a, b]);
        idle(&mut h, 2);
        let fresh = node(&h, "Checkbox", "Required");
        assert_ne!(held.id, fresh.id, "full target set matters even with unchanged first item");
        let before = (journal(&h), undo(&h));
        pointer(&mut h, fresh.rect, false);
        assert_eq!((journal(&h), undo(&h)), before);
        assert!(!field(&h, a).required);
        click(&mut h, "Required");
        assert!(field(&h, a).required && field(&h, b).required);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_forms_disabled_parent_measurement_and_narrow_real_parent_do_not_mutate_or_escape_bounds() {
        let (app, id) = prepared_form("comboBox");
        let mut h = fixture(app, buttons);
        for name in ["Event", "Form Field Type"] {
            let element = node(&h, "Select", name);
            assert!(h.state().parent.expand(0.5).contains_rect(element.rect));
        }
        for name in ["Form field name", "Form field default value", "Form field choices (separated by commas)"] {
            let element = node(&h, "TextField", name);
            assert!(h.state().parent.expand(0.5).contains_rect(element.rect));
        }
        h.state_mut().enabled = false;
        idle(&mut h, 2);
        let required = node(&h, "Checkbox", "Required");
        assert!(required.facts.unwrap().disabled);
        let before = (journal(&h), undo(&h), field(&h, id));
        click_rect(&mut h, required.rect);
        key(&mut h, Key::Space);
        assert_eq!((journal(&h), undo(&h), field(&h, id)), before);
        h.state_mut().enabled = true;
        h.state_mut().measuring = true;
        idle(&mut h, 2);
        let before = (journal(&h), undo(&h), field(&h, id));
        pointer(&mut h, required.rect, true);
        pointer(&mut h, required.rect, false);
        assert_eq!((journal(&h), undo(&h), field(&h, id)), before);
        h.state_mut().measuring = false;
        idle(&mut h, 3);
        click(&mut h, "Required");
        assert!(field(&h, id).required);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_forms_kind_change_and_button_action_change_cannot_recommit_the_old_editor() {
        let (mut app, id) = prepared_form("textField");
        // A form field takes events through button.addAction; button.set would make it a button.
        app.run("button.addAction", json!({"action": "url", "url": "https://example.com/original"})).unwrap();
        let mut h = fixture(app, buttons);
        type_text(&mut h, "Button URL", "https://example.com/pending");
        click(&mut h, "Delete Selected Action");
        assert_eq!(action(&h, id), None);
        assert_eq!(h.query_all_by_label("Button URL").count(), 0);
        no_replay(&mut h);
        type_text(&mut h, "Form field name", "Pending old kind");
        choose(&mut h, "Form Field Type", "Signature Field");
        assert_eq!(field(&h, id).kind, FieldKind::Signature);
        assert_eq!(h.query_all_by_label("Form field default value").count(), 0);
        no_replay(&mut h);
        commit(&mut h, "Form field name", "Fresh signature");
        assert_eq!(field(&h, id).kind, FieldKind::Signature);
        assert_eq!(field(&h, id).name, "Fresh signature");
        no_replay(&mut h);
    }

    #[test]
    fn ui223_forms_unlimited_unicode_draft_enter_then_undo_restores_authoritative_source() {
        let (app, id) = prepared_form("textField");
        let mut h = fixture(app, buttons);
        let text = format!("{} café", "Design field ".repeat(180));
        let before = undo(&h);
        type_text(&mut h, "Form field default value", &text);
        assert_eq!(field(&h, id).value, "Initial");
        assert_eq!(undo(&h), before);
        key(&mut h, Key::Enter);
        assert_eq!(field(&h, id).value, text);
        assert_eq!(undo(&h), before + 1);
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 3);
        assert_eq!(field(&h, id).value, "Initial");
        assert_eq!(node(&h, "TextField", "Form field default value").facts.unwrap().value.as_deref(), Some("Initial"));
        no_replay(&mut h);
    }

    /// FND-INTER Tests 8: "+" adds an action and "−" deletes one, each changing `button.list` by one, and after a delete
    /// focus is on a row (the one that followed) or on "+", never on nothing.
    #[test]
    fn fnd_inter_add_and_delete_change_the_list_by_one_and_focus_stays_on_a_row_or_add() {
        fn listed(h: &mut Harness<'_, Window>, id: ItemId) -> usize {
            let list = h.state_mut().app.session.execute("button.list", &json!({})).unwrap();
            let Some(button) = list.as_array().unwrap().iter().find(|b| b["id"] == json!(id.0)) else { return 0 };
            button["events"].as_array().unwrap().iter().map(|e| e["actions"].as_array().unwrap().len()).sum()
        }
        let mut app = app();
        let id = item(&mut app, 72);
        select(&mut app, &[id]);
        let mut h = fixture(app, buttons);
        let before = listed(&mut h, id);
        choose(&mut h, "Add Action", "Go To First Page");
        assert_eq!(listed(&mut h, id), before + 1);
        choose(&mut h, "Add Action", "Go To Last Page");
        assert_eq!(listed(&mut h, id), before + 2);
        let add = node(&h, "Button", "Add Action");

        click(&mut h, "Go To First Page, 1 of 2, on");
        click(&mut h, "Delete Selected Action");
        assert_eq!(listed(&mut h, id), before + 1);
        let list = node(&h, "List", "Actions");
        let focused = h.ctx.memory(|m| m.focused()).expect("focus stays on a control after a delete");
        let on_row = focused == list.id || h.ctx.read_response(focused).is_some_and(|r| list.rect.expand(0.5).contains(r.rect.center()));
        assert!(on_row, "the row that followed the deleted one takes focus");

        click(&mut h, "Delete Selected Action");
        assert_eq!(listed(&mut h, id), before);
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(add.id), "with no row after the deleted one, focus goes to +");
        no_replay(&mut h);
    }

    /// FND-INTER S04: with a row selected and focus in the list, Space switches the action off and Alt+Up moves it.
    #[test]
    fn fnd_inter_space_and_alt_arrows_act_on_the_focused_row() {
        let mut app = app();
        let id = item(&mut app, 72);
        select(&mut app, &[id]);
        app.run("button.set", json!({"action": "firstPage"})).unwrap();
        app.run("button.addAction", json!({"action": "lastPage"})).unwrap();
        let mut h = fixture(app, buttons);
        let enabled = |h: &Harness<'_, Window>| {
            let doc = &h.state().app.session.active().unwrap().doc;
            doc.item(id)
                .unwrap()
                .button
                .as_ref()
                .unwrap()
                .actions(designcraft_doc::ButtonEvent::ReleaseOrTap)
                .iter()
                .map(|e| e.enabled)
                .collect::<Vec<_>>()
        };

        click(&mut h, "Go To Last Page, 2 of 2, on");
        key(&mut h, Key::Space);
        assert_eq!(enabled(&h), [true, false], "Space switches the focused row's action off");
        key_mod(&mut h, Key::ArrowUp, Modifiers::ALT);
        assert_eq!(actions_of(&h, id), [ButtonAction::GoToLastPage { zoom: Zoom::Inherit }, ButtonAction::GoToFirstPage { zoom: Zoom::Inherit }]);
        assert_eq!(enabled(&h), [false, true], "Alt+Up moves the action with its switch");
        no_replay(&mut h);
    }
}

#[cfg(test)]
mod ui223_liquid_workflow_tests {
    use super::*;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded, record};
    use designcraft_doc::{Fitting, ItemId, LiquidRule, ObjectLiquid};
    use egui::{Event, Key, Modifiers, PointerButton};
    use egui_kittest::{Harness, kittest::Queryable};
    use std::collections::HashSet;
    use std::sync::Arc;

    struct Window {
        app: DesignApp,
        controls: Option<Arc<Recorded>>,
        parent: egui::Rect,
        enabled: bool,
        measuring: bool,
    }
    fn app() -> DesignApp {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"title": "Liquid workflow", "pages": 2, "facingPages": false})).unwrap();
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::pos2(500.0, 0.0), egui::vec2(500.0, 700.0)));
        app
    }
    fn item(app: &mut DesignApp, page: usize, x: i32) -> ItemId {
        let (si, _) = app.session.active().unwrap().doc.page_loc(page).unwrap();
        ItemId(app.run("frame.create", json!({"spread": si, "rect": [x, 72, x+60, 132]})).unwrap()["id"].as_u64().unwrap())
    }
    fn select(app: &mut DesignApp, ids: &[ItemId], page: usize) {
        app.run("selection.set", json!({"ids": ids.iter().map(|id| id.0).collect::<Vec<_>>()})).unwrap();
        // The real Page tool supplies this UI selection field; no control focus/value is forced.
        app.session.active_mut().unwrap().selection.page = Some(page);
        app.after_engine();
    }
    fn rule(app: &DesignApp, page: usize) -> LiquidRule {
        let doc = &app.session.active().unwrap().doc;
        let (si, pi) = doc.page_loc(page).unwrap();
        doc.spreads[si].pages[pi].liquid
    }
    fn constraints(app: &DesignApp, id: ItemId) -> Option<ObjectLiquid> {
        app.session.active().unwrap().doc.item(id).unwrap().liquid
    }
    fn graphic(app: &DesignApp, id: ItemId) -> designcraft_doc::Graphic {
        app.session.active().unwrap().doc.item(id).unwrap().graphic().unwrap().clone()
    }
    fn add_guide(app: &mut DesignApp, page: usize, orientation: &str, position: f64) {
        let (si, pi) = app.session.active().unwrap().doc.page_loc(page).unwrap();
        app.run("guide.add", json!({"spread": si, "page": pi, "orientation": orientation, "position": position})).unwrap();
        app.session.active_mut().unwrap().selection.page = Some(page);
    }
    fn guide(app: &DesignApp, page: usize, index: usize) -> designcraft_doc::Guide {
        let doc = &app.session.active().unwrap().doc;
        let (si, pi) = doc.page_loc(page).unwrap();
        doc.spreads[si].pages[pi].guides[index].clone()
    }
    fn guide_name(app: &DesignApp, page: usize, index: usize) -> String {
        let g = guide(app, page, index);
        format!("Liquid guide {}: {:?} at {} (Page {})", index + 1, g.orientation, g.position, app.session.active().unwrap().doc.page_name(page))
    }
    fn fixture(mut app: DesignApp) -> Harness<'static, Window> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(320.0, 720.0)).build_ui_state(
            move |ui, state: &mut Window| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), "");
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                state.parent = ui.max_rect();
                ui.add_enabled_ui(state.enabled, |ui| {
                    let ctx = ui.ctx().clone();
                    let mut render = |ui: &mut egui::Ui| {
                        state.controls = record(ui, egui::Id::NULL.with("liquid-workflow"), |ui| liquid(&mut state.app, ui)).1;
                    };
                    if state.measuring {
                        // A host measures a panel's content in an invisible sizing pass, as the framework's own hosts
                        // (testing::layout::body) do.
                        let sizing = egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap()).sizing_pass().invisible();
                        craft_ui_widgets::runtime::measure::run(&ctx, || ui.scope_builder(sizing, |ui| render(ui)));
                    } else {
                        render(ui);
                    }
                });
            },
            Window { app, controls: None, parent: egui::Rect::NOTHING, enabled: true, measuring: false },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }
    fn step(h: &mut Harness<'_, Window>) {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn event(h: &mut Harness<'_, Window>, event: Event) {
        h.input_mut().events.push(event);
        step(h);
    }
    fn idle(h: &mut Harness<'_, Window>, n: usize) {
        for _ in 0..n {
            step(h);
        }
    }
    fn key(h: &mut Harness<'_, Window>, key: Key) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
        idle(h, 2);
    }
    fn pointer(h: &mut Harness<'_, Window>, rect: egui::Rect, pressed: bool) {
        let pos = rect.center();
        event(h, Event::PointerMoved(pos));
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        idle(h, 2);
    }
    fn click_rect(h: &mut Harness<'_, Window>, rect: egui::Rect) {
        pointer(h, rect, true);
        pointer(h, rect, false);
    }
    fn click(h: &mut Harness<'_, Window>, name: &str) {
        let rect = h.get_by_label(name).rect();
        click_rect(h, rect);
    }
    fn choose(h: &mut Harness<'_, Window>, value: &str) {
        click(h, "Liquid Page Rule");
        click(h, value);
    }
    fn node(h: &Harness<'_, Window>, component: &str, name: &str) -> Element {
        let nodes: Vec<_> = h
            .state()
            .controls
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .filter(|e| e.part.is_none() && e.component == component && e.facts.as_ref().and_then(|f| f.name.as_deref()) == Some(name))
            .cloned()
            .collect();
        assert_eq!(nodes.len(), 1, "exactly one actual {component} with full name {name:?}");
        nodes[0].clone()
    }
    fn tab_to(h: &mut Harness<'_, Window>, id: egui::Id) {
        let mut seen = HashSet::new();
        loop {
            let focus = h.ctx.memory(|m| m.focused());
            if focus == Some(id) {
                return;
            }
            assert!(seen.insert(focus), "ordinary Tab must reach {id:?}");
            key(h, Key::Tab);
        }
    }
    fn undo(h: &Harness<'_, Window>) -> usize {
        h.state().app.session.active().unwrap().history.undo.len()
    }
    fn journal(h: &Harness<'_, Window>) -> Vec<(String, Value)> {
        h.state().app.session.journal.clone()
    }
    fn last(h: &Harness<'_, Window>, command: &str, payload: Value) {
        assert_eq!(h.state().app.session.journal.last(), Some(&(command.to_owned(), payload)));
    }
    fn no_replay(h: &mut Harness<'_, Window>) {
        let before = (journal(h), undo(h));
        idle(h, 4);
        assert_eq!((journal(h), undo(h)), before);
    }
    fn object_fixture() -> (DesignApp, ItemId, ItemId) {
        let mut app = app();
        let a = item(&mut app, 0, 72);
        let b = item(&mut app, 0, 172);
        select(&mut app, &[a, b], 0);
        app.run("liquid.pageRule", json!({"rule": "objectBased", "pages": [1]})).unwrap();
        (app, a, b)
    }

    #[test]
    fn ui223_liquid_all_existing_page_rules_target_only_the_actual_page_and_undo() {
        let mut app = app();
        select(&mut app, &[], 1);
        let mut h = fixture(app);
        for (expected, caption) in [
            (LiquidRule::Scale, "Scale"),
            (LiquidRule::ReCenter, "Re-center"),
            (LiquidRule::ObjectBased, "Object-based"),
            (LiquidRule::GuideBased, "Guide-based"),
            (LiquidRule::Off, "Off"),
        ] {
            let before = undo(&h);
            choose(&mut h, caption);
            last(&h, "liquid.pageRule", json!({"rule": expected, "pages": [2]}));
            assert_eq!(rule(&h.state().app, 1), expected);
            assert_eq!(rule(&h.state().app, 0), LiquidRule::Off);
            assert_eq!(undo(&h), before + 1);
            no_replay(&mut h);
        }
        let before = (journal(&h), undo(&h));
        choose(&mut h, "Off");
        assert_eq!((journal(&h), undo(&h)), before, "current rule remains a no-op");
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 3);
        assert_eq!(rule(&h.state().app, 1), LiquidRule::GuideBased);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_liquid_real_select_natural_tab_preview_escape_and_enter_commit_once() {
        let mut app = app();
        select(&mut app, &[], 0);
        let mut h = fixture(app);
        let field = node(&h, "Select", "Liquid Page Rule");
        assert_eq!(field.facts.unwrap().role, "ComboBox");
        tab_to(&mut h, field.id);
        let before = (journal(&h), undo(&h));
        key(&mut h, Key::Space);
        key(&mut h, Key::ArrowDown);
        assert_eq!((journal(&h), undo(&h)), before);
        key(&mut h, Key::Escape);
        assert_eq!((journal(&h), undo(&h)), before);
        assert_eq!(rule(&h.state().app, 0), LiquidRule::Off);
        key(&mut h, Key::Space);
        key(&mut h, Key::Home);
        key(&mut h, Key::ArrowDown);
        key(&mut h, Key::Enter);
        last(&h, "liquid.pageRule", json!({"rule": "scale", "pages": [1]}));
        assert_eq!(undo(&h), before.1 + 1);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_liquid_all_six_constraint_defaults_payloads_full_selection_and_undo() {
        let (app, a, b) = object_fixture();
        let mut h = fixture(app);
        assert_eq!(constraints(&h.state().app, a), None);
        for (name, payload) in [
            ("Height", json!({"resizeHeight":false})),
            ("Width", json!({"resizeWidth":false})),
            ("Top", json!({"pinTop":true})),
            ("Left", json!({"pinLeft":true})),
            ("Bottom", json!({"pinBottom":true})),
            ("Right", json!({"pinRight":true})),
        ] {
            let control = node(&h, "Checkbox", name);
            assert!(!control.facts.as_ref().unwrap().disabled);
            let _ = h.get_by_role_and_label(egui::accesskit::Role::CheckBox, name);
            let before = undo(&h);
            click(&mut h, name);
            last(&h, "liquid.object", payload);
            assert_eq!(undo(&h), before + 1);
            assert_eq!(constraints(&h.state().app, a), constraints(&h.state().app, b));
            no_replay(&mut h);
        }
        let actual = constraints(&h.state().app, a).unwrap();
        assert!(!actual.resize_height && !actual.resize_width && actual.pin_top && actual.pin_bottom && actual.pin_left && actual.pin_right);
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 3);
        assert!(!constraints(&h.state().app, a).unwrap().pin_right);
    }

    #[test]
    fn ui223_liquid_parent_inheritance_wrong_page_and_absent_selection_preserve_eligibility() {
        let mut app = app();
        let id = item(&mut app, 0, 72);
        select(&mut app, &[id], 0);
        // Set up the existing document/parent domain in memory, without a file or fake widget callback.
        let (ps, pp) = app.session.active().unwrap().doc.parent_page_for(0).unwrap();
        {
            let doc = Arc::make_mut(&mut app.session.active_mut().unwrap().doc);
            let (si, pi) = doc.page_loc(0).unwrap();
            Arc::make_mut(&mut doc.spreads[si]).pages[pi].liquid = LiquidRule::ControlledByParent;
            Arc::make_mut(&mut doc.parents[ps]).pages[pp].liquid = LiquidRule::ObjectBased;
        }
        app.after_engine();
        let mut h = fixture(app);
        assert!(object_based(&h.state().app.session.active().unwrap().doc, 0));
        assert!(!node(&h, "Checkbox", "Right").facts.unwrap().disabled);
        click(&mut h, "Right");
        last(&h, "liquid.object", json!({"pinRight":true}));
        assert!(constraints(&h.state().app, id).unwrap().pin_right);
        select(&mut h.state_mut().app, &[id], 1);
        idle(&mut h, 3);
        assert!(node(&h, "Checkbox", "Right").facts.unwrap().disabled);
        let before = (journal(&h), undo(&h));
        click(&mut h, "Right");
        assert_eq!((journal(&h), undo(&h)), before);
        select(&mut h.state_mut().app, &[], 0);
        idle(&mut h, 3);
        assert!(node(&h, "Checkbox", "Right").facts.unwrap().disabled);
        select(&mut h.state_mut().app, &[id], 0);
        {
            let doc = Arc::make_mut(&mut h.state_mut().app.session.active_mut().unwrap().doc);
            Arc::make_mut(&mut doc.parents[ps]).pages[pp].liquid = LiquidRule::Off;
        }
        h.state_mut().app.after_engine();
        idle(&mut h, 3);
        assert!(node(&h, "Checkbox", "Right").facts.unwrap().disabled);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_liquid_real_graphic_autofit_defaults_full_selection_turnoff_and_undo() {
        let mut app = app();
        let a = item(&mut app, 0, 72);
        let b = item(&mut app, 0, 172);
        // Original, deterministic 2x1 RGBA PNG bytes, inline only; file.place consumes base64 in memory.
        const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAADklEQVR4nGP4z8DwHwQBEPgD/U6VwW8AAAAASUVORK5CYII=";
        for id in [a, b] {
            app.run("file.place", json!({"base64":PNG,"name":"liquid-inline.png","frame":id.0})).unwrap();
        }
        select(&mut app, &[a, b], 0);
        assert_eq!(graphic(&app, a).auto_fit, Fitting::None, "real file.place-to-frame leaves Auto-Fit off, unlike grid placement");
        let mut h = fixture(app);
        assert!(!node(&h, "Checkbox", "Auto-Fit").facts.unwrap().disabled);
        let before = undo(&h);
        click(&mut h, "Auto-Fit");
        last(&h, "object.fittingOptions", json!({"autoFit":true}));
        assert_eq!(undo(&h), before + 1);
        assert_eq!(graphic(&h.state().app, a).auto_fit, Fitting::FillProportionally);
        assert_eq!(graphic(&h.state().app, b).auto_fit, Fitting::FillProportionally);
        let before_off = graphic(&h.state().app, a).xf;
        click(&mut h, "Auto-Fit");
        last(&h, "object.fittingOptions", json!({"autoFit":false}));
        assert_eq!(graphic(&h.state().app, a).auto_fit, Fitting::None);
        assert_eq!(graphic(&h.state().app, a).xf, before_off, "turning auto-fit off must not move the image");
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 3);
        assert_eq!(graphic(&h.state().app, a).auto_fit, Fitting::FillProportionally);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_liquid_guides_full_unique_names_raw_positions_exact_address_and_undo() {
        let mut app = app();
        add_guide(&mut app, 0, "vertical", 123.41);
        add_guide(&mut app, 0, "vertical", 123.44);
        add_guide(&mut app, 0, "vertical", 123.41);
        let names: Vec<_> = (0..3).map(|i| guide_name(&app, 0, i)).collect();
        assert_eq!(names.iter().collect::<HashSet<_>>().len(), 3);
        let mut h = fixture(app);
        let before = undo(&h);
        for name in &names {
            let _ = node(&h, "Checkbox", name);
            let _ = h.get_by_role_and_label(egui::accesskit::Role::CheckBox, name);
        }
        click(&mut h, &names[1]);
        last(&h, "guide.liquid", json!({"spread":0,"page":0,"index":1,"on":true}));
        assert_eq!(undo(&h), before + 1);
        assert!(!guide(&h.state().app, 0, 0).liquid && guide(&h.state().app, 0, 1).liquid && !guide(&h.state().app, 0, 2).liquid);
        assert_eq!(guide(&h.state().app, 0, 1).position, 123.44);
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 3);
        assert!(!guide(&h.state().app, 0, 1).liquid);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_liquid_held_guide_cancels_after_row_shift_and_fresh_target_recovers() {
        let mut app = app();
        add_guide(&mut app, 0, "vertical", 100.0);
        add_guide(&mut app, 0, "vertical", 200.0);
        add_guide(&mut app, 0, "vertical", 300.0);
        let held_name = guide_name(&app, 0, 1);
        let mut h = fixture(app);
        let held = node(&h, "Checkbox", &held_name);
        pointer(&mut h, held.rect, true);
        h.state_mut().app.run("guide.delete", json!({"spread":0,"page":0,"index":0})).unwrap();
        idle(&mut h, 3);
        let fresh_name = guide_name(&h.state().app, 0, 1);
        let fresh = node(&h, "Checkbox", &fresh_name);
        assert_ne!(held.id, fresh.id);
        assert_eq!(held.rect, fresh.rect, "old row coordinate now refers to a different guide");
        let before = (journal(&h), undo(&h));
        pointer(&mut h, fresh.rect, false);
        assert_eq!((journal(&h), undo(&h)), before);
        assert!(!guide(&h.state().app, 0, 1).liquid);
        click(&mut h, &fresh_name);
        last(&h, "guide.liquid", json!({"spread":0,"page":0,"index":1,"on":true}));
        assert!(guide(&h.state().app, 0, 1).liquid);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_liquid_held_constraint_cancels_on_full_selection_and_page_change() {
        let (app, a, b) = object_fixture();
        let mut h = fixture(app);
        select(&mut h.state_mut().app, &[a], 0);
        idle(&mut h, 3);
        let held = node(&h, "Checkbox", "Right");
        pointer(&mut h, held.rect, true);
        select(&mut h.state_mut().app, &[a, b], 0);
        idle(&mut h, 3);
        let fresh = node(&h, "Checkbox", "Right");
        assert_ne!(held.id, fresh.id);
        let before = (journal(&h), undo(&h));
        pointer(&mut h, fresh.rect, false);
        assert_eq!((journal(&h), undo(&h)), before);
        assert_eq!(constraints(&h.state().app, a), None);
        assert_eq!(constraints(&h.state().app, b), None);
        click(&mut h, "Right");
        assert!(constraints(&h.state().app, a).unwrap().pin_right && constraints(&h.state().app, b).unwrap().pin_right);
        let held = node(&h, "Checkbox", "Left");
        pointer(&mut h, held.rect, true);
        select(&mut h.state_mut().app, &[a, b], 1);
        idle(&mut h, 3);
        let changed = node(&h, "Checkbox", "Left");
        assert_ne!(held.id, changed.id);
        let before = (journal(&h), undo(&h));
        pointer(&mut h, changed.rect, false);
        assert_eq!((journal(&h), undo(&h)), before);
        select(&mut h.state_mut().app, &[a, b], 0);
        idle(&mut h, 3);
        click(&mut h, "Left");
        assert!(constraints(&h.state().app, a).unwrap().pin_left);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_liquid_same_uid_revert_and_new_document_cancel_held_input_with_fresh_recovery() {
        for preserve_uid in [false, true] {
            let (app, a, _) = object_fixture();
            let mut h = fixture(app);
            let held = node(&h, "Checkbox", "Width");
            pointer(&mut h, held.rect, true);
            let state = h.state().app.session.active().unwrap();
            let identity = (state.uid, state.identity_epoch);
            let mut replacement = designcraft_engine::DocState::new((*state.doc).clone(), None);
            replacement.selection = state.selection.clone();
            if preserve_uid {
                replacement.uid = identity.0;
                *h.state_mut().app.session.active_mut().unwrap() = replacement;
            } else {
                h.state_mut().app.session.add_document(replacement);
            }
            h.state_mut().app.after_engine();
            idle(&mut h, 3);
            let state = h.state().app.session.active().unwrap();
            assert_ne!(identity.1, state.identity_epoch);
            assert_eq!(state.uid == identity.0, preserve_uid);
            let fresh = node(&h, "Checkbox", "Width");
            assert_ne!(held.id, fresh.id);
            let before = (journal(&h), undo(&h));
            pointer(&mut h, fresh.rect, false);
            assert_eq!((journal(&h), undo(&h)), before);
            assert_eq!(constraints(&h.state().app, a), None);
            click(&mut h, "Width");
            last(&h, "liquid.object", json!({"resizeWidth":false}));
            assert!(!constraints(&h.state().app, a).unwrap().resize_width);
            no_replay(&mut h);
        }
    }

    #[test]
    fn ui223_liquid_disabled_measurement_bounds_absence_and_positive_recovery() {
        let (app, a, _) = object_fixture();
        let mut h = fixture(app);
        for (component, name) in [
            ("Select", "Liquid Page Rule"),
            ("Checkbox", "Auto-Fit"),
            ("Checkbox", "Height"),
            ("Checkbox", "Width"),
            ("Checkbox", "Top"),
            ("Checkbox", "Left"),
            ("Checkbox", "Bottom"),
            ("Checkbox", "Right"),
        ] {
            let control = node(&h, component, name);
            assert!(h.state().parent.expand(0.5).contains_rect(control.rect));
        }
        assert!(node(&h, "Checkbox", "Auto-Fit").facts.unwrap().disabled, "a plain frame is not a graphic");
        h.state_mut().enabled = false;
        idle(&mut h, 3);
        let right = node(&h, "Checkbox", "Right");
        assert!(right.facts.unwrap().disabled);
        let before = (journal(&h), undo(&h));
        click_rect(&mut h, right.rect);
        key(&mut h, Key::Space);
        assert_eq!((journal(&h), undo(&h)), before);
        h.state_mut().enabled = true;
        h.state_mut().measuring = true;
        idle(&mut h, 3);
        let before = (journal(&h), undo(&h));
        click_rect(&mut h, right.rect);
        assert_eq!((journal(&h), undo(&h)), before);
        h.state_mut().measuring = false;
        idle(&mut h, 3);
        click(&mut h, "Right");
        assert!(constraints(&h.state().app, a).unwrap().pin_right);
        no_replay(&mut h);
        h.state_mut().app.session.active_mut().unwrap().selection.page = Some(usize::MAX);
        idle(&mut h, 3);
        assert_eq!(h.query_all_by_label("Liquid Page Rule").count(), 0);
        select(&mut h.state_mut().app, &[a], 0);
        idle(&mut h, 3);
        click(&mut h, "Left");
        assert!(constraints(&h.state().app, a).unwrap().pin_left);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_liquid_open_rule_popup_cancels_on_page_change_and_accepts_fresh_input() {
        fn click(h: &mut Harness<'_, Window>, name: &str) {
            // The trigger and its expanded list share a name; bind to the actual control role.
            let role = if name == "Liquid Page Rule" { egui::accesskit::Role::ComboBox } else { egui::accesskit::Role::ListBoxOption };
            let rect = h.get_by_role_and_label(role, name).rect();
            click_rect(h, rect);
        }
        fn choose(h: &mut Harness<'_, Window>, value: &str, expected: egui::Id) {
            use egui_kittest::kittest::NodeT as _;
            let tree = h.root().accesskit_node().locate().1;
            let current = node(h, "Select", "Liquid Page Rule");
            assert_eq!(current.id, expected, "fresh choice stays on the actual new page control");
            assert!(current.facts.as_ref().is_some_and(|facts| !facts.disabled));
            let expanded = {
                let trigger = h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Liquid Page Rule");
                let access = trigger.accesskit_node();
                assert_eq!(access.locate(), (current.id.accesskit_id(), tree));
                assert!(!access.is_disabled());
                access.data().is_expanded().expect("the actual Select publishes its expanded state")
            };
            // Enter and the face are toggles. Open a closed list; never toggle an already open list shut.
            if !expanded {
                click(h, "Liquid Page Rule");
            }
            assert_eq!(node(h, "Select", "Liquid Page Rule").id, expected);
            let rect = {
                let trigger = h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Liquid Page Rule");
                let access = trigger.accesskit_node();
                assert_eq!(access.locate(), (expected.accesskit_id(), tree));
                assert!(!access.is_disabled());
                assert_eq!(access.data().is_expanded(), Some(true));
                let popup = h.get_by_role_and_label(egui::accesskit::Role::ListBox, "Liquid Page Rule");
                let mut ancestor = Some(popup);
                let mut owned = false;
                while let Some(node) = ancestor {
                    if access.controls().any(|root| root.id() == node.accesskit_node().id()) {
                        owned = true;
                        break;
                    }
                    ancestor = node.parent();
                }
                assert!(owned, "the actual current trigger owns this popup or one of its ancestors");
                let option = popup.get_by_role_and_label(egui::accesskit::Role::ListBoxOption, value);
                assert!(!option.accesskit_node().is_disabled());
                option.rect()
            };
            click_rect(h, rect);
        }
        let mut app = app();
        select(&mut app, &[], 0);
        let mut h = fixture(app);
        let first = node(&h, "Select", "Liquid Page Rule");
        click(&mut h, "Liquid Page Rule");
        key(&mut h, Key::ArrowDown);
        select(&mut h.state_mut().app, &[], 1);
        idle(&mut h, 3);
        let next = node(&h, "Select", "Liquid Page Rule");
        assert_ne!(first.id, next.id);
        let before = (journal(&h), undo(&h));
        key(&mut h, Key::Enter);
        assert_eq!((journal(&h), undo(&h)), before);
        assert_eq!(rule(&h.state().app, 0), LiquidRule::Off);
        assert_eq!(rule(&h.state().app, 1), LiquidRule::Off);
        choose(&mut h, "Scale", next.id);
        last(&h, "liquid.pageRule", json!({"rule": "scale", "pages": [2]}));
        assert_eq!(rule(&h.state().app, 1), LiquidRule::Scale);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_liquid_no_document_has_no_actions_and_new_document_recovers_normally() {
        let app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let mut h = fixture(app);
        assert_eq!(h.query_all_by_label("Liquid Page Rule").count(), 0);
        // The notice is framework text; no control or action stands beside it.
        assert!(h.state().controls.as_ref().unwrap().elements.iter().all(|e| e.component == "Text"));
        let before = journal(&h);
        key(&mut h, Key::Tab);
        key(&mut h, Key::Space);
        assert_eq!(journal(&h), before);
        h.state_mut().app.run("file.new", json!({"pages": 1})).unwrap();
        select(&mut h.state_mut().app, &[], 0);
        idle(&mut h, 3);
        choose(&mut h, "Object-based");
        last(&h, "liquid.pageRule", json!({"rule": "objectBased", "pages": [1]}));
        assert_eq!(rule(&h.state().app, 0), LiquidRule::ObjectBased);
        no_replay(&mut h);
    }
}

#[cfg(test)]
mod ui223_track_workflow_tests {
    use super::*;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded, record};
    use designcraft_doc::StoryId;
    use egui::{Event, Key, Modifiers, PointerButton};
    use egui_kittest::{Harness, kittest::Queryable};
    use std::{collections::HashSet, sync::Arc};
    struct Window {
        app: DesignApp,
        controls: Option<Arc<Recorded>>,
        parent: egui::Rect,
        enabled: bool,
        measuring: bool,
    }
    fn app() -> DesignApp {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages":1,"title":"Track workflow"})).unwrap();
        app
    }
    fn frame(app: &mut DesignApp, text: &str) -> StoryId {
        StoryId(
            app.run("frame.create", json!({"rect":[72,72,400,200],"content":"text","text":text,"caret":false})).unwrap()["story"].as_u64().unwrap(),
        )
    }
    fn tracked() -> (DesignApp, StoryId) {
        let mut app = app();
        let sid = frame(&mut app, "The cat sat");
        app.run("changes.track", json!({"on":true})).unwrap();
        app.run("text.select", json!({"story":sid.0,"anchor":4,"focus":7})).unwrap();
        app.run("text.insert", json!({"text":"dog"})).unwrap();
        (app, sid)
    }
    fn list(app: &mut DesignApp) -> Vec<Value> {
        app.session.execute("changes.list", &json!({})).unwrap().as_array().unwrap().clone()
    }
    fn text(app: &DesignApp, sid: StoryId) -> String {
        app.session.active().unwrap().doc.story(sid).unwrap().text.clone()
    }
    fn doc(app: &DesignApp) -> Value {
        serde_json::to_value(app.session.active().unwrap().doc.as_ref()).unwrap()
    }
    fn paint(shape: &egui::Shape, out: &mut Vec<(String, bool)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.job.text.clone(), t.galley.job.sections.iter().all(|s| s.format.strikethrough.width > 0.0))),
            egui::Shape::Vec(shapes) => {
                for s in shapes {
                    paint(s, out);
                }
            }
            _ => {}
        }
    }
    fn fixture(mut app: DesignApp) -> Harness<'static, Window> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(320.0, 720.0)).build_ui_state(
            move |ui, state: &mut Window| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), "");
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                state.parent = ui.max_rect();
                ui.add_enabled_ui(state.enabled, |ui| {
                    let ctx = ui.ctx().clone();
                    let mut render = |ui: &mut egui::Ui| {
                        state.controls = record(ui, egui::Id::NULL.with("track-workflow"), |ui| track_changes(&mut state.app, ui)).1;
                    };
                    if state.measuring {
                        // A host measures a panel's content in an invisible sizing pass, as the framework's own hosts
                        // (testing::layout::body) do.
                        let sizing = egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap()).sizing_pass().invisible();
                        craft_ui_widgets::runtime::measure::run(&ctx, || ui.scope_builder(sizing, |ui| render(ui)));
                    } else {
                        render(ui);
                    }
                });
            },
            Window { app, controls: None, parent: egui::Rect::NOTHING, enabled: true, measuring: false },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }
    fn step(h: &mut Harness<'_, Window>) {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn event(h: &mut Harness<'_, Window>, event: Event) {
        h.input_mut().events.push(event);
        step(h);
    }
    fn idle(h: &mut Harness<'_, Window>, n: usize) {
        for _ in 0..n {
            step(h);
        }
    }
    fn key(h: &mut Harness<'_, Window>, key: Key) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
        idle(h, 2);
    }
    fn pointer(h: &mut Harness<'_, Window>, rect: egui::Rect, pressed: bool) {
        let pos = rect.center();
        event(h, Event::PointerMoved(pos));
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        idle(h, 2);
    }
    fn click_rect(h: &mut Harness<'_, Window>, rect: egui::Rect) {
        pointer(h, rect, true);
        pointer(h, rect, false);
    }
    fn click(h: &mut Harness<'_, Window>, name: &str) {
        let rect = h.get_by_label(name).rect();
        click_rect(h, rect);
    }

    fn node(h: &Harness<'_, Window>, component: &str, name: &str) -> Element {
        let nodes: Vec<_> = h
            .state()
            .controls
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .filter(|e| e.part.is_none() && e.component == component && e.facts.as_ref().and_then(|f| f.name.as_deref()) == Some(name))
            .cloned()
            .collect();
        assert_eq!(nodes.len(), 1, "exactly one actual {component} with full name {name:?}");
        nodes[0].clone()
    }
    fn tab_to(h: &mut Harness<'_, Window>, id: egui::Id) {
        let mut seen = HashSet::new();
        loop {
            let focus = h.ctx.memory(|m| m.focused());
            if focus == Some(id) {
                return;
            }
            assert!(seen.insert(focus), "ordinary Tab must reach {id:?}");
            key(h, Key::Tab);
        }
    }
    fn undo(h: &Harness<'_, Window>) -> usize {
        h.state().app.session.active().unwrap().history.undo.len()
    }
    fn journal(h: &Harness<'_, Window>) -> Vec<(String, Value)> {
        h.state().app.session.journal.clone()
    }
    fn last(h: &Harness<'_, Window>, command: &str, payload: Value) {
        assert_eq!(h.state().app.session.journal.last(), Some(&(command.to_owned(), payload)));
    }
    fn no_replay(h: &mut Harness<'_, Window>) {
        let before = (journal(h), undo(h));
        idle(h, 4);
        assert_eq!((journal(h), undo(h)), before);
    }

    fn track_native_click(h: &mut Harness<'_, Window>, name: &str) {
        let rect = h.get_by_label(name).rect();
        let pos = rect.center();
        event(h, Event::PointerMoved(pos));
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        let pressed_at = h.ctx.input(|i| i.time);
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        let held_for = h.ctx.input(|i| i.time) - pressed_at;
        let native_limit = h.ctx.options(|o| o.input_options.max_click_duration);
        assert!(held_for > 0.0 && held_for <= native_limit, "the actual native gesture must remain a click: {held_for}s > {native_limit}s");
        assert!(h.ctx.input(|i| i.pointer.any_click()), "the real egui input path must report a click before looking for effects");
        idle(h, 2);
    }

    #[test]
    fn ui223_track_checkbox_default_pointer_payload_undo_and_no_idle_edit() {
        let app = app();
        assert!(!app.session.active().unwrap().doc.settings.track_changes);
        let mut h = fixture(app);
        let control = node(&h, "Checkbox", "Track Changes in All Stories");
        assert_eq!(control.facts.unwrap().role, "CheckBox");
        let before = undo(&h);
        click(&mut h, "Track Changes in All Stories");
        last(&h, "changes.track", json!({"on":true}));
        assert!(h.state().app.session.active().unwrap().doc.settings.track_changes);
        assert_eq!(undo(&h), before + 1);
        assert_eq!(h.query_all_by_label("Accept All").count(), 0);
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 3);
        assert!(!h.state().app.session.active().unwrap().doc.settings.track_changes);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_track_real_excerpt_selects_exact_story_full_range_without_document_or_history_edit() {
        let (mut app, sid) = tracked();
        let changes = list(&mut app);
        let change = changes.iter().find(|c| c["kind"] == "deleted").unwrap().clone();
        let protected = designcraft_engine::DocState::new((*app.session.active().unwrap().doc).clone(), None);
        app.session.add_document(protected);
        app.session.set_active(0);
        app.after_engine();
        let other_doc = serde_json::to_value(app.session.documents()[1].doc.as_ref()).unwrap();
        let other_selection = app.session.documents()[1].selection.clone();
        let mut h = fixture(app);
        let before_doc = doc(&h.state().app);
        let before = undo(&h);
        track_native_click(&mut h, &track_row_name("Show in the text", &change));
        last(&h, "text.select", json!({"story":sid.0,"anchor":change["start"],"focus":change["end"]}));
        let selection = h.state().app.session.active().unwrap().selection.text.as_ref().unwrap();
        assert_eq!(selection.story, sid);
        assert_eq!(selection.anchor, 4);
        assert_eq!(selection.focus, 7);
        assert_eq!(doc(&h.state().app), before_doc);
        assert_eq!(undo(&h), before);
        assert_eq!(serde_json::to_value(h.state().app.session.documents()[1].doc.as_ref()).unwrap(), other_doc);
        assert_eq!(h.state().app.session.documents()[1].selection, other_selection);
        no_replay(&mut h);
    }

    #[test]
    fn ui223_track_each_accept_reject_kind_has_real_domain_effect_and_exact_undo() {
        for (kind, action, command, expected) in [
            ("deleted", "Accept", "changes.accept", "The dog sat"),
            ("deleted", "Reject", "changes.reject", "The catdog sat"),
            ("inserted", "Accept", "changes.accept", "The catdog sat"),
            ("inserted", "Reject", "changes.reject", "The cat sat"),
        ] {
            let (mut app, sid) = tracked();
            let change = list(&mut app).into_iter().find(|c| c["kind"] == kind).unwrap();
            let mut h = fixture(app);
            let before_doc = doc(&h.state().app);
            let before = undo(&h);
            let name = track_row_name(action, &change);
            let control = node(&h, "Button", &name);
            assert_eq!(control.facts.unwrap().role, "Button");
            let _ = h.get_by_role_and_label(egui::accesskit::Role::Button, &name);
            click(&mut h, &name);
            last(&h, command, json!({"story":change["story"],"start":change["start"]}));
            assert_eq!(text(&h.state().app, sid), expected);
            assert_eq!(undo(&h), before + 1);
            let remaining = list(&mut h.state_mut().app);
            assert_eq!(remaining.len(), 1);
            assert!(remaining.iter().all(|c| c["kind"] != kind));
            h.state_mut().app.run("edit.undo", json!({})).unwrap();
            idle(&mut h, 3);
            assert_eq!(doc(&h.state().app), before_doc);
            assert_eq!(undo(&h), before);
            no_replay(&mut h);
        }
    }

    #[test]
    fn ui223_track_bulk_accept_reject_all_stories_not_other_document_and_undo_once() {
        for (action, command, expected) in [("Accept All", "changes.acceptAll", "The dog sat"), ("Reject All", "changes.rejectAll", "The cat sat")] {
            let (mut app, sid) = tracked();
            let second = frame(&mut app, "Second");
            app.run("text.select", json!({"story":second.0,"anchor":6,"focus":6})).unwrap();
            app.run("text.insert", json!({"text":" added"})).unwrap();
            let protected = designcraft_engine::DocState::new((*app.session.active().unwrap().doc).clone(), None);
            app.session.add_document(protected);
            app.session.set_active(0);
            app.after_engine();
            let protected_doc = serde_json::to_value(app.session.documents()[1].doc.as_ref()).unwrap();
            let protected_history = app.session.documents()[1].history.undo.len();
            let mut h = fixture(app);
            let before_doc = doc(&h.state().app);
            let before = undo(&h);
            click(&mut h, action);
            last(&h, command, json!({}));
            assert_eq!(text(&h.state().app, sid), expected);
            assert_eq!(text(&h.state().app, second), if action == "Accept All" { "Second added" } else { "Second" });
            assert!(list(&mut h.state_mut().app).is_empty());
            assert_eq!(undo(&h), before + 1);
            assert_eq!(serde_json::to_value(h.state().app.session.documents()[1].doc.as_ref()).unwrap(), protected_doc);
            assert_eq!(h.state().app.session.documents()[1].history.undo.len(), protected_history);
            h.state_mut().app.run("edit.undo", json!({})).unwrap();
            idle(&mut h, 3);
            assert_eq!(doc(&h.state().app), before_doc);
            no_replay(&mut h);
        }
    }

    #[test]
    fn ui223_track_excerpt_preserves_forty_unicode_scalars_newline_marker_and_deleted_strike() {
        // The framework draws the excerpt as its own component (ChangeExcerpt), which paints the struck caption.
        let mut app = app();
        let original = format!("{}TAIL MUST NOT APPEAR", "é\n".repeat(25));
        let sid = frame(&mut app, &original);
        app.run("changes.track", json!({"on":true})).unwrap();
        app.run("text.select", json!({"story":sid.0,"anchor":0,"focus":original.len()})).unwrap();
        app.run("text.delete", json!({})).unwrap();
        let change = list(&mut app).into_iter().next().unwrap();
        assert_eq!(change["text"], original);
        let preview = original.chars().take(40).collect::<String>().replace('\n', "¶");
        let mut h = fixture(app);
        let name = track_row_name("Show in the text", &change);
        let _ = h.get_by_label(&name);
        assert!(!name.contains("TAIL MUST NOT APPEAR"));
        let reported =
            h.state().controls.as_ref().unwrap().elements.iter().any(|e| e.facts.as_ref().and_then(|f| f.name.as_deref()) == Some(name.as_str()));
        assert!(reported, "the excerpt is a framework action");
        let mut painted = Vec::new();
        for clipped in &h.output().shapes {
            paint(&clipped.shape, &mut painted);
        }
        assert!(
            painted.iter().any(|(text, struck)| text == &format!("Deleted “{preview}”") && *struck),
            "actual paint must preserve all caption/preview strike-through, not just an accessibility string: {painted:?}"
        );
        track_native_click(&mut h, &name);
        last(&h, "text.select", json!({"story":sid.0,"anchor":0,"focus":original.len()}));
        no_replay(&mut h);
    }

    #[test]
    fn ui223_track_natural_tab_enter_space_ready_actions_commit_once() {
        let (mut app, _) = tracked();
        let change = list(&mut app).into_iter().find(|c| c["kind"] == "inserted").unwrap();
        let mut h = fixture(app);
        let name = track_row_name("Accept", &change);
        let control = node(&h, "Button", &name);
        tab_to(&mut h, control.id);
        let before = undo(&h);
        key(&mut h, Key::Enter);
        assert_eq!(undo(&h), before + 1);
        last(&h, "changes.accept", json!({"story":change["story"],"start":change["start"]}));
        let bulk = node(&h, "Button", "Reject All");
        tab_to(&mut h, bulk.id);
        let before = undo(&h);
        key(&mut h, Key::Space);
        assert_eq!(undo(&h), before + 1);
        last(&h, "changes.rejectAll", json!({}));
        assert!(list(&mut h.state_mut().app).is_empty());
        no_replay(&mut h);
    }

    #[test]
    fn ui223_track_held_row_same_preview_full_span_but_changed_tail_cancels_and_recovers() {
        let mut app = app();
        let sid = frame(&mut app, "");
        app.run("changes.track", json!({"on":true})).unwrap();
        app.run("text.select", json!({"story":sid.0,"anchor":0,"focus":0})).unwrap();
        let first = format!("{}x", "A".repeat(40));
        app.run("text.insert", json!({"text":first})).unwrap();
        let old = list(&mut app).remove(0);
        let name = track_row_name("Accept", &old);
        let mut h = fixture(app);
        let held = node(&h, "Button", &name);
        pointer(&mut h, held.rect, true);
        h.state_mut().app.run("text.select", json!({"story":sid.0,"anchor":0,"focus":41})).unwrap();
        h.state_mut().app.run("text.insert", json!({"text":format!("{}y","A".repeat(40))})).unwrap();
        idle(&mut h, 3);
        let new = list(&mut h.state_mut().app).remove(0);
        assert_eq!(old["start"], new["start"]);
        assert_eq!(old["end"], new["end"]);
        assert_eq!(old["kind"], new["kind"]);
        assert_ne!(old["text"], new["text"]);
        assert_eq!(track_row_name("Accept", &new), name);
        let fresh = node(&h, "Button", &name);
        assert_ne!(held.id, fresh.id);
        let before = (journal(&h), undo(&h));
        pointer(&mut h, fresh.rect, false);
        assert_eq!((journal(&h), undo(&h)), before);
        click(&mut h, &name);
        last(&h, "changes.accept", json!({"story":sid.0,"start":0}));
        assert!(list(&mut h.state_mut().app).is_empty());
        no_replay(&mut h);
    }

    #[test]
    fn ui223_track_held_bulk_collection_change_cancels_instead_of_resolving_new_snapshot() {
        let (mut app, _) = tracked();
        let deleted = list(&mut app).into_iter().find(|c| c["kind"] == "deleted").unwrap();
        let mut h = fixture(app);
        let held = node(&h, "Button", "Accept All");
        pointer(&mut h, held.rect, true);
        h.state_mut().app.run("changes.reject", json!({"story":deleted["story"],"start":deleted["start"]})).unwrap();
        idle(&mut h, 3);
        assert_eq!(list(&mut h.state_mut().app).len(), 1);
        let fresh = node(&h, "Button", "Accept All");
        assert_ne!(held.id, fresh.id);
        let before = (journal(&h), undo(&h));
        pointer(&mut h, fresh.rect, false);
        assert_eq!((journal(&h), undo(&h)), before);
        click(&mut h, "Accept All");
        last(&h, "changes.acceptAll", json!({}));
        assert!(list(&mut h.state_mut().app).is_empty());
        no_replay(&mut h);
    }

    #[test]
    fn ui223_track_same_uid_replacement_switch_and_close_never_retarget_held_action() {
        for preserve_uid in [true, false] {
            let (mut app, _) = tracked();
            let change = list(&mut app).remove(0);
            let name = track_row_name("Reject", &change);
            let mut h = fixture(app);
            let held = node(&h, "Button", &name);
            pointer(&mut h, held.rect, true);
            let old = h.state().app.session.active().unwrap();
            let identity = (old.uid, old.identity_epoch);
            let protected_doc = doc(&h.state().app);
            let mut replacement = designcraft_engine::DocState::new((*old.doc).clone(), None);
            replacement.selection = old.selection.clone();
            if preserve_uid {
                replacement.uid = identity.0;
                *h.state_mut().app.session.active_mut().unwrap() = replacement;
            } else {
                h.state_mut().app.session.add_document(replacement);
            }
            h.state_mut().app.after_engine();
            idle(&mut h, 3);
            let active = h.state().app.session.active().unwrap();
            assert_ne!(active.identity_epoch, identity.1);
            assert_eq!(active.uid == identity.0, preserve_uid);
            let fresh = node(&h, "Button", &name);
            assert_ne!(held.id, fresh.id);
            let before = (journal(&h), undo(&h));
            pointer(&mut h, fresh.rect, false);
            assert_eq!((journal(&h), undo(&h)), before);
            if !preserve_uid {
                assert_eq!(serde_json::to_value(h.state().app.session.documents()[0].doc.as_ref()).unwrap(), protected_doc);
            }
            click(&mut h, &name);
            last(&h, "changes.reject", json!({"story":change["story"],"start":change["start"]}));
            let bulk = node(&h, "Button", "Accept All");
            pointer(&mut h, bulk.rect, true);
            let active = h.state().app.session.active_index().unwrap();
            h.state_mut().app.session.close_document(active);
            h.state_mut().app.after_engine();
            idle(&mut h, 3);
            let before = journal(&h);
            pointer(&mut h, bulk.rect, false);
            assert_eq!(journal(&h), before, "closing cannot release a held bulk action into another document");
        }
    }

    #[test]
    fn ui223_track_disabled_measurement_narrow_parent_and_positive_recovery() {
        let (mut app, _) = tracked();
        let change = list(&mut app).remove(0);
        let name = track_row_name("Accept", &change);
        let mut h = fixture(app);
        for element in h.state().controls.as_ref().unwrap().elements.iter().filter(|e| e.part.is_none()) {
            assert!(h.state().parent.expand(0.5).contains_rect(element.rect), "{} {:?}", element.component, element.rect);
        }
        h.state_mut().enabled = false;
        idle(&mut h, 3);
        let action = node(&h, "Button", &name);
        assert!(action.facts.unwrap().disabled);
        let before = (journal(&h), undo(&h));
        click_rect(&mut h, action.rect);
        assert_eq!((journal(&h), undo(&h)), before);
        h.state_mut().enabled = true;
        h.state_mut().measuring = true;
        idle(&mut h, 3);
        let before = (journal(&h), undo(&h));
        click_rect(&mut h, action.rect);
        assert_eq!((journal(&h), undo(&h)), before);
        h.state_mut().measuring = false;
        idle(&mut h, 3);
        click(&mut h, &name);
        last(&h, "changes.accept", json!({"story":change["story"],"start":change["start"]}));
        no_replay(&mut h);
    }

    #[test]
    fn ui223_track_no_document_is_empty_and_inert() {
        let empty = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let mut h = fixture(empty);
        assert_eq!(h.query_all_by_label("Track Changes in All Stories").count(), 0);
        assert!(h.state().controls.as_ref().unwrap().elements.is_empty());
        let before = journal(&h);
        key(&mut h, Key::Tab);
        key(&mut h, Key::Enter);
        assert_eq!(journal(&h), before);
    }
}

#[cfg(test)]
mod ui223_tags_xml_workflow_tests {
    use super::*;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded, record};
    use designcraft_doc::{ItemId, StoryId};
    use egui::{Event, Key, Modifiers, PointerButton};
    use egui_kittest::{Harness, kittest::Queryable};
    use std::{collections::HashSet, sync::Arc};
    struct Window {
        app: DesignApp,
        controls: Option<Arc<Recorded>>,
        parent: egui::Rect,
        enabled: bool,
        measuring: bool,
        /// A click reached a pass of the frame. A framework layout that changes on the click runs the frame again
        /// (a discarded pass), and the last pass no longer holds the input.
        clicked: bool,
    }
    fn app() -> DesignApp {
        let services = crate::Services {
            read: Some(Box::new(|path| std::fs::read(path).map_err(|e| e.to_string()))),
            write: Some(Box::new(|path, bytes| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
            ..Default::default()
        };
        let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
        app.run("file.new", json!({"pages": 1, "title": "Tags workflow"})).unwrap();
        app
    }
    fn frame(app: &mut DesignApp, text: &str, y: f64) -> (StoryId, ItemId) {
        let v = app.run("frame.create", json!({"rect":[72,y,400,100],"content":"text","text":text,"caret":false})).unwrap();
        (StoryId(v["story"].as_u64().unwrap()), ItemId(v["id"].as_u64().unwrap()))
    }
    fn body() -> (DesignApp, StoryId, ItemId) {
        let mut app = app();
        let (sid, id) = frame(&mut app, "The cat sat", 72.0);
        app.run("xml.tag", json!({"tag":"Body", "ids":[id.0]})).unwrap();
        app.run("selection.set", json!({"ids":[id.0]})).unwrap();
        (app, sid, id)
    }
    fn text(app: &DesignApp, sid: StoryId) -> String {
        app.session.active().unwrap().doc.story(sid).unwrap().text.clone()
    }
    fn xml(app: &mut DesignApp) -> String {
        app.session.execute("file.exportXml", &json!({})).unwrap()["text"].as_str().unwrap().to_owned()
    }
    fn names(app: &mut DesignApp) -> Vec<String> {
        app.session.execute("xml.tags", &json!({})).unwrap()["tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    }
    fn apply_name(tag: &str) -> String {
        format!("Tag the selection <{tag}>")
    }
    fn structure_name(app: &mut DesignApp, id: ItemId) -> String {
        let structure = app.session.execute("xml.structure", &json!({})).unwrap();
        let row = structure["tree"].as_array().unwrap().iter().find(|row| row["kind"] != json!("text") && row["frame"] == json!(id.0)).unwrap();
        let preview: String = row["text"].as_str().unwrap_or("").chars().take(40).collect();
        format!("Structure <{}> {} (Object {})", row["tag"].as_str().unwrap(), preview, id.0)
    }
    /// A Structure row as AccessKit reports it.
    struct StructureRow {
        id: egui::accesskit::NodeId,
        rect: egui::Rect,
        selected: Option<bool>,
        focused: bool,
        disabled: bool,
    }
    fn structure_row(h: &Harness<'_, Window>, name: &str) -> StructureRow {
        use egui_kittest::kittest::NodeT as _;
        let row = h.get_by_role_and_label(egui::accesskit::Role::TreeItem, name);
        let access = row.accesskit_node();
        StructureRow {
            id: access.locate().0,
            rect: row.rect(),
            selected: access.is_selected(),
            focused: access.is_focused(),
            disabled: access.is_disabled(),
        }
    }
    /// Moves key focus to the Structure row named `name` as a keyboard user does: Tab to the list, one stop, then the
    /// arrow keys down its rows.
    fn focus_row(h: &mut Harness<'_, Window>, name: &str) {
        fn in_list(h: &Harness<'_, Window>) -> bool {
            use egui_kittest::kittest::NodeT as _;
            h.query_all_by_role(egui::accesskit::Role::TreeItem).any(|row| row.accesskit_node().is_focused())
        }
        for _ in 0..64 {
            if in_list(h) {
                break;
            }
            key(h, Key::Tab);
        }
        assert!(in_list(h), "ordinary Tab reaches the Structure list");
        for _ in 0..64 {
            let row = structure_row(h, name);
            assert!(!row.disabled);
            if row.focused {
                return;
            }
            key(h, Key::ArrowDown);
        }
        panic!("the arrow keys must reach the Structure row {name:?}");
    }
    fn painted(h: &Harness<'_, Window>) -> Vec<String> {
        fn collect(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
                egui::Shape::Vec(v) => {
                    for s in v {
                        collect(s, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for shape in &h.output().shapes {
            collect(&shape.shape, &mut out);
        }
        out
    }
    fn fixture(mut app: DesignApp) -> Harness<'static, Window> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(320.0, 1400.0)).build_ui_state(
            move |ui, state: &mut Window| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), "");
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                state.parent = ui.max_rect();
                state.clicked |= ui.input(|i| i.pointer.any_click());
                ui.add_enabled_ui(state.enabled, |ui| {
                    let ctx = ui.ctx().clone();
                    let mut render = |ui: &mut egui::Ui| {
                        state.controls = record(ui, egui::Id::NULL.with("tags-xml-workflow"), |ui| tags(&mut state.app, ui)).1;
                    };
                    if state.measuring {
                        // A host measures a panel's content in an invisible sizing pass, as the framework's own hosts
                        // (testing::layout::body) do.
                        let sizing = egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap()).sizing_pass().invisible();
                        craft_ui_widgets::runtime::measure::run(&ctx, || ui.scope_builder(sizing, |ui| render(ui)));
                    } else {
                        render(ui);
                    }
                });
            },
            Window { app, controls: None, parent: egui::Rect::NOTHING, enabled: true, measuring: false, clicked: false },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }
    fn step(h: &mut Harness<'_, Window>) {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn event(h: &mut Harness<'_, Window>, event: Event) {
        h.input_mut().events.push(event);
        step(h);
    }
    fn idle(h: &mut Harness<'_, Window>, n: usize) {
        for _ in 0..n {
            step(h);
        }
    }
    fn key(h: &mut Harness<'_, Window>, key: Key) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
        idle(h, 2);
    }
    fn pointer(h: &mut Harness<'_, Window>, rect: egui::Rect, pressed: bool) {
        let pos = rect.center();
        event(h, Event::PointerMoved(pos));
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        idle(h, 2);
    }
    fn click_rect(h: &mut Harness<'_, Window>, rect: egui::Rect) {
        let pos = rect.center();
        event(h, Event::PointerMoved(pos));
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.state_mut().clicked = false;
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        assert!(h.state().clicked, "a genuine short native click must have occurred");
        idle(h, 2);
    }
    fn click(h: &mut Harness<'_, Window>, name: &str) {
        let rect = h.get_by_label(name).rect();
        click_rect(h, rect);
    }

    fn node(h: &Harness<'_, Window>, component: &str, name: &str) -> Element {
        let nodes: Vec<_> = h
            .state()
            .controls
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .filter(|e| e.part.is_none() && e.component == component && e.facts.as_ref().and_then(|f| f.name.as_deref()) == Some(name))
            .cloned()
            .collect();
        assert_eq!(nodes.len(), 1, "exactly one actual {component} with full name {name:?}");
        nodes[0].clone()
    }
    fn tab_to(h: &mut Harness<'_, Window>, id: egui::Id) {
        use egui_kittest::kittest::{NodeT as _, Queryable as _};
        let tree = h.root().accesskit_node().locate().1;
        let targets: Vec<_> =
            h.state().controls.as_ref().unwrap().elements.iter().filter(|element| element.id == id && element.part.is_none()).cloned().collect();
        assert_eq!(targets.len(), 1, "ordinary Tab has exactly one current SDK target");
        let target = &targets[0];
        let facts = target.facts.as_ref().expect("the actual target reports its control facts");
        let name = facts.name.as_deref().expect("the actual target has its full name");
        assert!(!facts.disabled);
        let role = match target.component {
            "TextField" => egui::accesskit::Role::TextInput,
            "Button" => egui::accesskit::Role::Button,
            component => panic!("unqualified Tags Tab target {component}"),
        };
        let mut seen = HashSet::new();
        loop {
            let current = node(h, target.component, name);
            assert_eq!(current.id, id, "ordinary Tab stays on the actual current target");
            assert!(current.facts.as_ref().is_some_and(|facts| !facts.disabled));
            let reached = {
                let actual = h.get_by_role_and_label(role, name);
                let access = actual.accesskit_node();
                assert_eq!(access.locate(), (id.accesskit_id(), tree));
                assert!(!access.is_disabled());
                access.is_focused()
            };
            if reached {
                return;
            }
            let focused: Vec<_> = {
                let root = h.queryable_node();
                std::iter::once(root)
                    .chain(root.children_recursive())
                    .filter_map(|node| {
                        let access = node.accesskit_node();
                        access.is_focused().then(|| access.id())
                    })
                    .collect()
            };
            assert!(seen.insert(focused), "ordinary Tab must reach the actual {role:?} named {name:?}");
            key(h, Key::Tab);
        }
    }
    fn undo(h: &Harness<'_, Window>) -> usize {
        h.state().app.session.active().unwrap().history.undo.len()
    }
    fn journal(h: &Harness<'_, Window>) -> Vec<(String, Value)> {
        h.state().app.session.journal.clone()
    }
    fn last(h: &Harness<'_, Window>, command: &str, payload: Value) {
        assert_eq!(h.state().app.session.journal.last(), Some(&(command.to_owned(), payload)));
    }
    fn no_replay(h: &mut Harness<'_, Window>) {
        let before = (journal(h), undo(h));
        idle(h, 4);
        assert_eq!((journal(h), undo(h)), before);
    }

    #[test]
    fn real_parent_new_tag_is_explicit_trimmed_and_has_one_atomic_undo_step() {
        let mut h = fixture(app());
        let original = h.state().app.session.active().unwrap().doc.clone();
        let field = node(&h, "TextField", "New tag");
        let before = (journal(&h), undo(&h));
        tab_to(&mut h, field.id);
        event(&mut h, Event::Text("  Fresh_Tag  ".into()));
        key(&mut h, Key::Enter);
        assert_eq!((journal(&h), undo(&h)), before, "typing/Enter is only a UI draft");
        key(&mut h, Key::Escape);
        let new = node(&h, "Button", "New");
        tab_to(&mut h, new.id);
        key(&mut h, Key::Space);
        last(&h, "xml.newTag", json!({"name":"Fresh_Tag"}));
        assert_eq!(undo(&h), before.1 + 1);
        assert!(names(&mut h.state_mut().app).contains(&"Fresh_Tag".into()));
        let committed = h.state().app.session.active().unwrap().doc.clone();
        let selection = h.state().app.session.active().unwrap().selection.clone();
        let unchanged = journal(&h);
        click(&mut h, "New");
        assert_eq!(journal(&h), unchanged, "success cleared the actual field draft; blank New does not dispatch");
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), original.as_ref());
        h.state_mut().app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), committed.as_ref());
        assert_eq!(h.state().app.session.active().unwrap().selection, selection);
        no_replay(&mut h);
    }

    #[test]
    fn unbounded_plain_name_and_escape_keep_native_drafts_while_engine_refusal_remains_authoritative() {
        fn click(h: &mut Harness<'_, Window>, name: &str) {
            use egui_kittest::kittest::NodeT as _;
            let expected = node(h, "Button", name);
            let tree = h.root().accesskit_node().locate().1;
            let rect = {
                let button = h.get_by_role_and_label(egui::accesskit::Role::Button, name);
                let access = button.accesskit_node();
                assert_eq!(access.locate(), (expected.id.accesskit_id(), tree));
                assert_eq!(access.label().as_deref(), Some(name));
                assert!(!access.is_disabled());
                button.rect()
            };
            click_rect(h, rect);
        }
        let mut h = fixture(app());
        let long = format!("Tag{}", "a".repeat(280));
        let field = node(&h, "TextField", "New tag");
        tab_to(&mut h, field.id);
        event(&mut h, Event::Text(long.clone()));
        key(&mut h, Key::Escape);
        click(&mut h, "New");
        assert!(names(&mut h.state_mut().app).contains(&long));
        let tag = node(&h, "Button", &apply_name(&long));
        let delete = node(&h, "Button", &format!("Delete <{long}>"));
        assert!(tag.rect.right() <= delete.rect.left(), "a real unlimited tag name must not cover its real Delete action");
        for n in [&tag, &delete] {
            assert!(h.state().parent.expand(1.0).contains_rect(n.rect));
        }

        let field = node(&h, "TextField", "New tag");
        tab_to(&mut h, field.id);
        event(&mut h, Event::Text("9 invalid".into()));
        key(&mut h, Key::Escape);
        let before = (journal(&h), undo(&h), h.state().app.session.active().unwrap().doc.clone());
        click(&mut h, "New");
        assert_eq!((journal(&h), undo(&h)), (before.0.clone(), before.1));
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), before.2.as_ref());
        assert!(h.state().app.ui.status.contains("Tags:"));
        assert!(h.state().app.ui.status.contains("valid XML name"));
        click(&mut h, "New");
        assert_eq!((journal(&h), undo(&h)), (before.0, before.1), "a refused draft remains refused, not silently cleared or rewritten");
        no_replay(&mut h);
    }

    #[test]
    fn multi_object_tag_untag_and_definition_delete_retain_real_domain_and_atomic_undo() {
        let mut app = app();
        let (_, a) = frame(&mut app, "Alpha", 72.0);
        let (_, b) = frame(&mut app, "Beta", 200.0);
        app.run("xml.newTag", json!({"name":"Body"})).unwrap();
        app.run("selection.set", json!({"ids":[b.0,a.0]})).unwrap();
        let mut h = fixture(app);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let history = undo(&h);
        click(&mut h, &apply_name("Body"));
        last(&h, "xml.tag", json!({"tag":"Body"}));
        for id in [a, b] {
            assert_eq!(h.state().app.session.active().unwrap().doc.item(id).unwrap().xml_tag, "Body");
        }
        assert_eq!(undo(&h), history + 1);
        let after = h.state().app.session.active().unwrap().doc.clone();
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), before.as_ref());
        h.state_mut().app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), after.as_ref());
        idle(&mut h, 2);
        click(&mut h, "Untag Selection");
        last(&h, "xml.tag", json!({"tag":null}));
        for id in [a, b] {
            assert!(h.state().app.session.active().unwrap().doc.item(id).unwrap().xml_tag.is_empty());
        }
        click(&mut h, &apply_name("Body"));
        let before_delete = h.state().app.session.active().unwrap().doc.clone();
        let history = undo(&h);
        click(&mut h, "Delete <Body>");
        last(&h, "xml.deleteTag", json!({"name":"Body"}));
        assert!(!names(&mut h.state_mut().app).contains(&"Body".into()));
        for id in [a, b] {
            assert!(h.state().app.session.active().unwrap().doc.item(id).unwrap().xml_tag.is_empty());
        }
        assert_eq!(undo(&h), history + 1);
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), before_delete.as_ref());
        no_replay(&mut h);
    }

    #[test]
    fn selected_text_has_priority_over_its_selected_frame_and_untags_inline_without_retagging_the_frame() {
        let (mut app, sid, id) = body();
        app.run("xml.newTag", json!({"name":"Em"})).unwrap();
        app.run("text.select", json!({"story":sid.0,"anchor":4,"focus":7})).unwrap();
        let mut h = fixture(app);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let selection = h.state().app.session.active().unwrap().selection.clone();
        let history = undo(&h);
        click(&mut h, &apply_name("Em"));
        last(&h, "xml.tagText", json!({"tag":"Em"}));
        assert_eq!(undo(&h), history + 1, "nested type.char and the root tag command are one user undo step");
        assert!(journal(&h).iter().any(|(c, p)| c == "type.char" && p == &json!({"xmlTag":"Em"})));
        assert_eq!(h.state().app.session.active().unwrap().doc.item(id).unwrap().xml_tag, "Body");
        assert!(xml(&mut h.state_mut().app).contains("<Body>The <Em>cat</Em> sat</Body>"));
        let after = h.state().app.session.active().unwrap().doc.clone();
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), before.as_ref());
        assert_eq!(h.state().app.session.active().unwrap().selection, selection);
        h.state_mut().app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), after.as_ref());
        idle(&mut h, 2);
        click(&mut h, "Untag Selection");
        last(&h, "xml.tagText", json!({"tag":null}));
        assert!(!xml(&mut h.state_mut().app).contains("<Em>"));
        assert_eq!(h.state().app.session.active().unwrap().doc.item(id).unwrap().xml_tag, "Body");
        assert_eq!(text(&h.state().app, sid), "The cat sat");
        no_replay(&mut h);
    }

    #[test]
    fn structure_uses_actual_reading_order_full_object_identity_and_row_navigation() {
        let mut app = app();
        let prefix = "word ".repeat(8);
        let (_, lower) = frame(&mut app, &format!("{prefix}lower-tail"), 240.0);
        let (_, upper) = frame(&mut app, &format!("{prefix}upper-tail"), 72.0);
        app.run("xml.tag", json!({"tag":"Body","ids":[lower.0,upper.0]})).unwrap();
        let info = app.session.execute("xml.structure", &json!({})).unwrap();
        assert_eq!(info["elements"][0]["id"], json!(upper.0));
        assert_eq!(info["elements"][1]["id"], json!(lower.0));
        let a = structure_name(&mut app, upper);
        let b = structure_name(&mut app, lower);
        assert_ne!(a, b);
        let mut h = fixture(app);
        let an = structure_row(&h, &a);
        let bn = structure_row(&h, &b);
        assert_ne!(an.id, bn.id);
        assert!(an.rect.top() < bn.rect.top());
        for n in [&an, &bn] {
            assert!(h.state().parent.expand(1.0).contains_rect(n.rect), "the full wrapped row fits the narrow real parent");
        }
        assert!(painted(&h).contains(&a));
        assert!(painted(&h).contains(&b));
        assert_ne!(an.selected, Some(true));
        let before = undo(&h);
        focus_row(&mut h, &a);
        key(&mut h, Key::Enter);
        last(&h, "selection.set", json!({"ids":[upper.0]}));
        assert_eq!(undo(&h), before);
        assert_eq!(structure_row(&h, &a).selected, Some(true), "the activated row reports its selected state");
        assert_ne!(structure_row(&h, &b).selected, Some(true));
        focus_row(&mut h, &b);
        key(&mut h, Key::Space);
        last(&h, "selection.set", json!({"ids":[lower.0]}));
        assert_eq!(undo(&h), before);
        assert_eq!(structure_row(&h, &b).selected, Some(true));
        assert_ne!(structure_row(&h, &a).selected, Some(true), "selecting another row deselects the first");
        no_replay(&mut h);
    }

    #[test]
    fn dtd_real_picker_validate_query_and_delete_keep_original_history_and_explicit_result_lifetime() {
        use crate::app::file_dialogs::testing::answer_with;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("valid.dtd");
        let dtd = "<!ELEMENT Root (ZBody)>\n<!ELEMENT ZBody (#PCDATA)>";
        std::fs::write(&path, dtd).unwrap();
        let (mut app, _, id) = body();
        app.run("xml.tag", json!({"tag":"ZBody", "ids":[id.0]})).unwrap();
        app.answer_dialogs(answer_with(Some(path.to_string_lossy().into_owned())));
        let mut h = fixture(app);
        let history = undo(&h);
        click(&mut h, "Load DTD…");
        assert!(h.state().app.file_dialogs_pending());
        h.state_mut().app.settle_dialogs();
        idle(&mut h, 2);
        last(&h, "xml.loadDtd", json!({"path":path.to_string_lossy()}));
        assert_eq!(undo(&h), history + 1);
        assert_eq!(h.state().app.session.active().unwrap().doc.xml.dtd, dtd);
        let before = (journal(&h), undo(&h));
        click(&mut h, "Validate");
        assert_eq!((journal(&h), undo(&h)), before);
        assert!(painted(&h).contains(&"The structure is valid.".to_owned()));
        h.state_mut().app.run("xml.newTag", json!({"name":"Another"})).unwrap();
        idle(&mut h, 2);
        assert!(painted(&h).contains(&"The structure is valid.".to_owned()), "ordinary edits do not silently expire prior validation");
        let before_delete = h.state().app.session.active().unwrap().doc.clone();
        let history = undo(&h);
        click(&mut h, "Delete DTD");
        last(&h, "xml.deleteDtd", json!({}));
        assert_eq!(undo(&h), history + 1);
        assert!(h.state().app.session.active().unwrap().doc.xml.dtd.is_empty());
        assert!(!painted(&h).contains(&"The structure is valid.".to_owned()));
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), before_delete.as_ref());
        no_replay(&mut h);
    }

    #[test]
    fn invalid_dtd_problem_paths_are_the_actual_query_results_and_survive_until_an_explicit_clear() {
        let (mut app, _, _) = body();
        app.run("xml.loadDtd", json!({"text":"<!ELEMENT Root (Missing)>\n<!ELEMENT Missing EMPTY>"})).unwrap();
        let actual = app.session.execute("xml.validate", &json!({})).unwrap();
        assert!(!actual["problems"].as_array().unwrap().is_empty());
        let mut h = fixture(app);
        let before = (journal(&h), undo(&h));
        click(&mut h, "Validate");
        assert_eq!((journal(&h), undo(&h)), before);
        let messages: Vec<_> = actual["problems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| format!("⚠ {}: {}", p["path"].as_str().unwrap(), p["message"].as_str().unwrap()))
            .collect();
        for m in &messages {
            assert!(painted(&h).contains(m), "the real engine problem is rendered verbatim: {m}");
        }
        h.state_mut().app.run("xml.newTag", json!({"name":"Unrelated"})).unwrap();
        idle(&mut h, 2);
        for m in &messages {
            assert!(painted(&h).contains(m));
        }
        h.state_mut().app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(None));
        click(&mut h, "Load DTD…");
        h.state_mut().app.settle_dialogs();
        idle(&mut h, 2);
        for m in &messages {
            assert!(!painted(&h).contains(m), "the original Load action clears results even when its real picker is cancelled");
        }
        no_replay(&mut h);
    }

    /// The Auto Tag Frames button tags the untagged frames (by name, else text_1, image_1, …) and says how many.
    #[test]
    fn auto_tag_frames_tags_the_untagged_frames_and_reports() {
        let mut app = app();
        let (_, head) = frame(&mut app, "Title", 72.0);
        app.run("frame.create", json!({"rect":[72,300,300,100],"content":"graphic"})).unwrap();
        app.run("object.rename", json!({"id": head.0, "name": "headline"})).unwrap();
        let mut h = fixture(app);
        click(&mut h, "Auto Tag Frames");
        idle(&mut h, 2);
        let structure = h.state_mut().app.session.execute("xml.structure", &json!({})).unwrap();
        let tags: Vec<&str> = structure["elements"].as_array().unwrap().iter().filter_map(|e| e["tag"].as_str()).collect();
        assert_eq!(tags, ["headline", "image_1"]);
        assert_eq!(h.state().app.ui.status, "Auto Tag Frames: 2 frames tagged");
        click(&mut h, "Auto Tag Frames");
        idle(&mut h, 2);
        assert_eq!(h.state().app.ui.status, "Auto Tag Frames: no untagged frames");
    }

    /// A tagged frame with a table opens to its cells in the Structure; a click on one selects that cell.
    #[test]
    fn a_structure_element_with_a_table_lists_its_cells_and_selects_the_clicked_one() {
        let mut app = app();
        let (sid, id) = frame(&mut app, "", 72.0);
        app.run("text.select", json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
        app.run("xml.tag", json!({"tag":"Body", "ids":[id.0]})).unwrap();
        app.run("selection.set", json!({"ids":[id.0]})).unwrap();
        let cells = app.session.execute("xml.cells", &json!({"id": id.0})).unwrap();
        assert_eq!(cells["cells"].as_array().map(Vec::len), Some(4));
        let mut h = fixture(app);
        click(&mut h, &format!("▸ Table Cells (Object {})", id.0));
        idle(&mut h, 2);
        assert!(painted(&h).iter().any(|t| t.contains("0:0")), "the first cell is listed as column:row: {:?}", painted(&h));
    }

    #[test]
    fn xml_import_and_export_use_real_picker_completions_real_files_and_the_existing_document_binding() {
        use crate::app::file_dialogs::testing::answer_with;
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input.xml");
        std::fs::write(&input, "<Root><Body>Replacement &amp; preserved</Body></Root>").unwrap();
        let (mut app, sid, _) = body();
        let original = app.session.active().unwrap().doc.clone();
        let owner = app.session.active().unwrap().uid;
        app.answer_dialogs(answer_with(Some(input.to_string_lossy().into_owned())));
        let mut h = fixture(app);
        let history = undo(&h);
        click(&mut h, "Import XML…");
        assert!(h.state().app.file_dialogs_pending());
        h.state_mut().app.run("file.new", json!({"pages":1,"title":"Protected other document"})).unwrap();
        let protected_uid = h.state().app.session.active().unwrap().uid;
        let protected = h.state().app.session.active().unwrap().doc.clone();
        h.state_mut().app.settle_dialogs();
        idle(&mut h, 2);
        assert_eq!(
            h.state().app.session.active().unwrap().uid,
            owner,
            "the existing real document-bound continuation activates its original document"
        );
        last(&h, "file.importXml", json!({"path":input.to_string_lossy()}));
        assert_eq!(text(&h.state().app, sid), "Replacement & preserved");
        assert_eq!(undo(&h), history + 1);
        let other = h.state().app.session.documents().iter().find(|d| d.uid == protected_uid).unwrap();
        assert_eq!(other.doc.as_ref(), protected.as_ref());
        let imported = h.state().app.session.active().unwrap().doc.clone();
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), original.as_ref());
        h.state_mut().app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), imported.as_ref());
        idle(&mut h, 2);
        let expected = xml(&mut h.state_mut().app);
        let output = dir.path().join("output.xml");
        h.state_mut().app.answer_dialogs(answer_with(Some(output.to_string_lossy().into_owned())));
        let history = undo(&h);
        click(&mut h, "Export XML…");
        assert!(h.state().app.file_dialogs_pending());
        h.state_mut().app.settle_dialogs();
        idle(&mut h, 2);
        assert_eq!(std::fs::read_to_string(&output).unwrap(), expected);
        assert_eq!(undo(&h), history);
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), imported.as_ref());
        no_replay(&mut h);
    }

    #[test]
    fn cancelled_failed_and_closed_document_dialog_answers_do_not_mutate_another_document() {
        use crate::app::file_dialogs::testing::answer_with;
        let (mut app, _, _) = body();
        app.answer_dialogs(answer_with(None));
        let mut h = fixture(app);
        for label in ["Load DTD…", "Import XML…", "Export XML…"] {
            let before = (journal(&h), undo(&h), h.state().app.session.active().unwrap().doc.clone());
            click(&mut h, label);
            h.state_mut().app.settle_dialogs();
            idle(&mut h, 2);
            assert_eq!(undo(&h), before.1);
            assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), before.2.as_ref());
            assert_eq!(journal(&h), before.0, "cancel never executes a domain command");
        }
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("missing.dtd");
        h.state_mut().app.answer_dialogs(answer_with(Some(bad.to_string_lossy().into_owned())));
        let before = (journal(&h), undo(&h), h.state().app.session.active().unwrap().doc.clone());
        click(&mut h, "Load DTD…");
        h.state_mut().app.settle_dialogs();
        idle(&mut h, 2);
        assert_eq!((journal(&h), undo(&h)), (before.0, before.1));
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), before.2.as_ref());
        assert!(!h.state().app.ui.status.is_empty());
        let input = dir.path().join("valid.xml");
        std::fs::write(&input, "<Root><Body>must not arrive</Body></Root>").unwrap();
        h.state_mut().app.answer_dialogs(answer_with(Some(input.to_string_lossy().into_owned())));
        click(&mut h, "Import XML…");
        h.state_mut().app.run("file.close", json!({"force":true})).unwrap();
        h.state_mut().app.run("file.new", json!({"pages":1,"title":"Survivor"})).unwrap();
        let protected = h.state().app.session.active().unwrap().doc.clone();
        let before = (journal(&h), undo(&h));
        h.state_mut().app.settle_dialogs();
        idle(&mut h, 2);
        assert_eq!((journal(&h), undo(&h)), before);
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), protected.as_ref());
        assert!(h.state().app.ui.status.contains("closed"));
        no_replay(&mut h);
    }

    #[test]
    fn held_tag_action_cannot_retarget_a_different_ordered_selection_and_fresh_native_input_recovers() {
        let (mut app, _, a) = body();
        let (_, b) = frame(&mut app, "Other", 240.0);
        app.run("selection.set", json!({"ids":[a.0]})).unwrap();
        let mut h = fixture(app);
        let held = node(&h, "Button", &apply_name("Body"));
        pointer(&mut h, held.rect, true);
        h.state_mut().app.run("selection.set", json!({"ids":[b.0,a.0]})).unwrap();
        idle(&mut h, 2);
        let fresh = node(&h, "Button", &apply_name("Body"));
        assert_ne!(held.id, fresh.id);
        let before = (journal(&h), undo(&h));
        pointer(&mut h, fresh.rect, false);
        assert_eq!((journal(&h), undo(&h)), before);
        assert!(h.state().app.session.active().unwrap().doc.item(b).unwrap().xml_tag.is_empty());
        click_rect(&mut h, fresh.rect);
        last(&h, "xml.tag", json!({"tag":"Body"}));
        for id in [a, b] {
            assert_eq!(h.state().app.session.active().unwrap().doc.item(id).unwrap().xml_tag, "Body");
        }
        no_replay(&mut h);
    }

    #[test]
    fn a_move_that_reaches_the_top_hands_key_focus_to_the_other_move() {
        use egui_kittest::kittest::NodeT as _;
        let mut app = app();
        let (_, upper) = frame(&mut app, "Upper", 72.0);
        let (_, lower) = frame(&mut app, "Lower", 240.0);
        app.run("xml.tag", json!({"tag":"Body","ids":[upper.0, lower.0]})).unwrap();
        app.run("selection.set", json!({"ids":[]})).unwrap();
        let name = structure_name(&mut app, lower);
        let mut h = fixture(app);
        let row = structure_row(&h, &name);
        click_rect(&mut h, row.rect);
        let up = node(&h, "Button", "Move Up");
        tab_to(&mut h, up.id);
        key(&mut h, Key::Enter);
        let first = h.state_mut().app.session.execute("xml.structure", &json!({})).unwrap()["elements"][0]["id"].clone();
        assert_eq!(first, json!(lower.0), "the row moved to the top");
        assert!(node(&h, "Button", "Move Up").facts.as_ref().is_some_and(|facts| facts.disabled));
        let focused = |name: &str| h.get_by_role_and_label(egui::accesskit::Role::Button, name).accesskit_node().is_focused();
        assert!(focused("Move Down"), "key focus is not lost when the pressed move turns off");
    }

    #[test]
    fn held_structure_action_binds_full_content_beyond_the_same_forty_scalar_preview() {
        let mut app = app();
        let prefix = "x".repeat(40);
        let (sid, id) = frame(&mut app, &format!("{prefix}old"), 72.0);
        app.run("xml.tag", json!({"tag":"Body","ids":[id.0]})).unwrap();
        app.run("selection.set", json!({"ids":[]})).unwrap();
        let name = structure_name(&mut app, id);
        let mut h = fixture(app);
        let held = structure_row(&h, &name);
        pointer(&mut h, held.rect, true);
        h.state_mut().app.run("text.select", json!({"story":sid.0,"anchor":40,"focus":43})).unwrap();
        h.state_mut().app.run("text.insert", json!({"text":"new"})).unwrap();
        h.state_mut().app.run("selection.set", json!({"ids":[]})).unwrap();
        idle(&mut h, 2);
        assert_eq!(structure_name(&mut h.state_mut().app, id), name, "a preview is not a semantic identity");
        let fresh = structure_row(&h, &name);
        assert_ne!(held.id, fresh.id);
        let before = (journal(&h), undo(&h));
        pointer(&mut h, fresh.rect, false);
        assert_eq!((journal(&h), undo(&h)), before);
        click_rect(&mut h, fresh.rect);
        last(&h, "selection.set", json!({"ids":[id.0]}));
        assert_eq!(undo(&h), before.1);
        no_replay(&mut h);
    }

    #[test]
    fn document_replacement_resets_only_the_current_draft_and_cancels_held_tag_creation() {
        fn click(h: &mut Harness<'_, Window>, name: &str) {
            use egui_kittest::kittest::NodeT as _;
            let expected = node(h, "Button", name);
            let tree = h.root().accesskit_node().locate().1;
            let rect = {
                let button = h.get_by_role_and_label(egui::accesskit::Role::Button, name);
                let access = button.accesskit_node();
                assert_eq!(access.locate(), (expected.id.accesskit_id(), tree));
                assert_eq!(access.label().as_deref(), Some(name));
                assert!(!access.is_disabled());
                button.rect()
            };
            click_rect(h, rect);
        }
        for same_uid in [false, true] {
            let mut h = fixture(app());
            let f = node(&h, "TextField", "New tag");
            tab_to(&mut h, f.id);
            event(&mut h, Event::Text("OldDraft".into()));
            key(&mut h, Key::Escape);
            let held = node(&h, "Button", "New");
            pointer(&mut h, held.rect, true);
            let replacement = {
                let old = h.state().app.session.active().unwrap();
                let mut next = designcraft_engine::DocState::new((*old.doc).clone(), None);
                if same_uid {
                    next.uid = old.uid;
                    assert_ne!(next.identity_epoch, old.identity_epoch);
                }
                next
            };
            *h.state_mut().app.session.active_mut().unwrap() = replacement;
            h.state_mut().app.after_engine();
            idle(&mut h, 2);
            let fresh = node(&h, "Button", "New");
            assert_ne!(held.id, fresh.id);
            let before = (journal(&h), undo(&h));
            pointer(&mut h, fresh.rect, false);
            assert_eq!((journal(&h), undo(&h)), before);
            click(&mut h, "New");
            assert_eq!((journal(&h), undo(&h)), before, "the previous document draft never leaks");
            let f = node(&h, "TextField", "New tag");
            tab_to(&mut h, f.id);
            event(&mut h, Event::Text("FreshDraft".into()));
            key(&mut h, Key::Escape);
            click(&mut h, "New");
            assert!(names(&mut h.state_mut().app).contains(&"FreshDraft".into()));
            assert!(!names(&mut h.state_mut().app).contains(&"OldDraft".into()));
            no_replay(&mut h);
        }
    }

    #[test]
    fn narrow_parent_disabled_sdk_measurement_and_empty_document_remain_honest() {
        let (app, _, _) = body();
        let mut h = fixture(app);
        let before = (journal(&h), undo(&h), h.state().app.session.active().unwrap().doc.clone());
        let delete_rect = h.get_by_label("Delete <Body>").rect();
        let markers_rect = h.get_by_label("Show Tag Markers").rect();
        let load_rect = h.get_by_label("Load DTD…").rect();
        h.state_mut().enabled = false;
        idle(&mut h, 2);
        click_rect(&mut h, delete_rect);
        click_rect(&mut h, markers_rect);
        h.state_mut().enabled = true;
        h.state_mut().measuring = true;
        idle(&mut h, 2);
        click_rect(&mut h, delete_rect);
        click_rect(&mut h, load_rect);
        assert_eq!((journal(&h), undo(&h)), (before.0, before.1));
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), before.2.as_ref());
        assert!(!h.state().app.file_dialogs_pending());
        h.state_mut().measuring = false;
        idle(&mut h, 2);
        let old = h.state().app.ui.tag_markers;
        let history = undo(&h);
        click(&mut h, "Show Tag Markers");
        assert_ne!(h.state().app.ui.tag_markers, old);
        assert_eq!(undo(&h), history);
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), before.2.as_ref());
        for e in h.state().controls.as_ref().unwrap().elements.iter().filter(|e| e.part.is_none()) {
            assert!(h.state().parent.expand(1.0).contains_rect(e.rect), "genuine {} must fit the actual narrow parent", e.component);
        }
        h.state_mut().app.run("file.close", json!({"force":true})).unwrap();
        idle(&mut h, 2);
        assert!(h.state().controls.as_ref().is_none_or(|c| c.elements.is_empty()));
    }
}
