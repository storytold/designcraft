//! The panels: their ids, names, icons and contents. `panel_docking` places them in the docking layout; the
//! float-only panels (Type › Tabs) open there as floating windows that never dock.

use crate::{DesignApp, panels};

/// (id, label, icon) of the Properties · Pages · Layers group of the default dock.
pub const DOCK_TABS: &[(&str, &str, &str)] =
    &[("properties", "Properties", "panel-properties"), ("pages", "Pages", "panel-pages"), ("layers", "Layers", "panel-layers")];

/// (id, label, icon) of the other dock panels, which start in the iconic column.
pub const ICON_PANELS: &[(&str, &str, &str)] = &[
    ("stroke", "Stroke", "panel-stroke"),
    ("swatches", "Swatches", "panel-swatches"),
    ("color", "Color", "panel-color"),
    ("gradient", "Gradient", "tool-gradient"),
    ("effects", "Effects", "panel-effects"),
    ("paragraphStyles", "Paragraph Styles", "panel-pstyles"),
    ("characterStyles", "Character Styles", "panel-cstyles"),
    ("objectStyles", "Object Styles", "frame-dashed"),
    ("character", "Character", "panel-character"),
    ("typography", "Typography", "panel-typography"),
    ("glyphs", "Glyphs", "panel-character"),
    ("paragraph", "Paragraph", "panel-paragraph"),
    ("story", "Story", "panel-text-frame"),
    ("textWrap", "Text Wrap", "panel-wrap"),
    ("table", "Table", "panel-table"),
    ("align", "Align", "panel-align"),
    ("pathfinder", "Pathfinder", "tool-scissors"),
    ("flexLayout", "Flex Layout", "panel-flex"),
    ("links", "Links", "panel-links"),
    ("info", "Info", "panel-info"),
    ("preflight", "Preflight", "panel-preflight"),
    ("separations", "Separations Preview", "panel-swatches"),
    ("attributes", "Attributes", "panel-attributes"),
    ("conditions", "Conditional Text", "panel-conditions"),
    ("notes", "Notes", "panel-notes"),
    ("library", "Library", "panel-library"),
    ("hyperlinks", "Hyperlinks", "panel-hyperlinks"),
    ("bookmarks", "Bookmarks", "panel-bookmarks"),
    ("articles", "Articles", "panel-articles"),
    ("tags", "Tags", "panel-tags"),
    ("book", "Book", "panel-library"),
    ("states", "Object States", "panel-articles"),
    ("buttons", "Buttons and Forms", "panel-articles"),
    ("liquid", "Liquid Layout", "panel-pages"),
    ("media", "Media", "panel-articles"),
    ("transitions", "Page Transitions", "panel-pages"),
    ("trackChanges", "Track Changes", "panel-articles"),
    ("scripts", "Scripts", "panel-library"),
    ("dataMerge", "Data Merge", "panel-datamerge"),
];

/// Panels that only float, outside the docking layout: the Tabs panel from Type › Tabs and the
/// Exports panel from the status bar, plus the Story Editor.
pub const FLOATING_PANELS: &[(&str, &str)] = &[
    ("tabs", "Tabs"),
    ("exports", "Exports"),
    (crate::story_editor::PANEL, "Story Editor"),
];

/// Every panel: the default dock's, the iconic column's and the float-only ones.
pub fn all_panels() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    DOCK_TABS.iter().map(|p| (p.0, p.1)).chain(ICON_PANELS.iter().map(|p| (p.0, p.1))).chain(FLOATING_PANELS.iter())
}

/// The English name of panel `id`.
pub fn panel_label(id: &str) -> &'static str {
    all_panels().find(|p| p.0 == id).map_or("Panel", |p| p.1)
}

/// The title panel `id` shows in place of its name while it says something that changes, such as a count; `None`
/// shows the panel's translated name. The dock reads the titles each frame and builds its panel specs again only when
/// one of them changed.
pub fn panel_title(app: &DesignApp, id: &str) -> Option<String> {
    match id {
        crate::story_editor::PANEL => crate::story_editor::title(app),
        _ => None,
    }
}

/// The panels showing a changing title ([`panel_title`]), with that title.
pub fn panel_titles(app: &DesignApp) -> Vec<(String, String)> {
    all_panels().filter_map(|(id, _, _)| panel_title(app, id).map(|title| ((*id).to_owned(), title))).collect()
}

/// Panels that lay out their own scrolling parts (the Pages panel: parents, pages, footer; the Story Editor, whose text
/// scrolls inside it).
pub fn scrolls_itself(id: &str) -> bool {
    matches!(id, "pages" | crate::story_editor::PANEL)
}

/// The contents of an icon-column panel.
pub fn panel_body(app: &mut DesignApp, ui: &mut egui::Ui, id: &str) {
    match id {
        "properties" => panels::properties::show(app, ui),
        crate::story_editor::PANEL => crate::story_editor::body(app, ui),
        "pages" => panels::pages::show(app, ui),
        "layers" => panels::layers::show(app, ui),
        "swatches" => panels::swatches::show(app, ui),
        "paragraphStyles" => panels::styles::paragraph(app, ui),
        "characterStyles" => panels::styles::character(app, ui),
        "objectStyles" => panels::styles::object(app, ui),
        "stroke" => panels::properties::stroke_panel(app, ui),
        "character" => panels::properties::character_panel(app, ui),
        "typography" => panels::typography::show(app, ui),
        "glyphs" => panels::glyphs::show(app, ui),
        "paragraph" => panels::properties::paragraph_panel(app, ui),
        "story" => panels::story::show(app, ui),
        "textWrap" => panels::properties::wrap_panel(app, ui),
        "align" => panels::properties::align_panel(app, ui),
        "pathfinder" => panels::properties::pathfinder_panel(app, ui),
        "flexLayout" => panels::properties::flex_panel(app, ui),
        "color" => panels::swatches::color_panel(app, ui),
        "gradient" => panels::swatches::gradient_panel(app, ui),
        "effects" => panels::properties::effects_panel(app, ui),
        "links" => panels::properties::links_panel(app, ui),
        "preflight" => panels::properties::preflight_panel(app, ui),
        "exports" => panels::exports::show(app, ui),
        "attributes" => panels::properties::attributes_panel(app, ui),
        "conditions" => panels::conditions::show(app, ui),
        "notes" => panels::notes::show(app, ui),
        "separations" => panels::separations::show(app, ui),
        "library" => panels::library::show(app, ui),
        "hyperlinks" => panels::interactive::hyperlinks(app, ui),
        "bookmarks" => panels::interactive::bookmarks(app, ui),
        "articles" => panels::interactive::articles(app, ui),
        "tags" => panels::interactive::tags(app, ui),
        "book" => panels::library::book(app, ui),
        "states" => panels::interactive::states(app, ui),
        "buttons" => panels::interactive::buttons(app, ui),
        "liquid" => panels::interactive::liquid(app, ui),
        "media" => panels::interactive::media(app, ui),
        "transitions" => panels::interactive::transitions(app, ui),
        "trackChanges" => panels::interactive::track_changes(app, ui),
        "scripts" => panels::library::scripts(app, ui),
        "dataMerge" => panels::datamerge::show(app, ui),
        "table" => panels::table::show(app, ui),
        "tabs" => panels::tabs::show(app, ui),
        _ => panels::properties::info_panel(app, ui),
    }
}

/// Panels that only float, outside the dock and the docking layout (the Tabs and Exports panels).
pub(crate) fn float_only(id: &str) -> bool {
    FLOATING_PANELS.iter().any(|p| p.0 == id)
}

/// The float-only panels' windows (the Tabs and Exports panels). The docking layout draws the other
/// floating panels.
pub fn float_only_windows(app: &mut DesignApp, ctx: &egui::Context) {
    let t = Tokens::get(ctx);
    for (id, at) in app.ui.floating.clone() {
        if !float_only(&id) {
            continue;
        }
        let label = crate::i18n::tr(&app.ui.language, panel_label(&id)).to_owned();
        let mut open = true;
        let mut w = egui::Window::new(label.clone())
            .id(egui::Id::unique(("floating_panel", &id)))
            .title_bar(false)
            .default_pos(egui::pos2(at[0], at[1]))
            .default_width(if id == "tabs" {
                560.0
            } else if id == "exports" {
                380.0
            } else {
                256.0
            })
            .resizable(true)
            .frame(egui::Frame::window(&ctx.global_style()).fill(t.panel).inner_margin(egui::Margin::same(0)));
        // The Tabs panel moves over the text frame it edits, at the column's width.
        if id == "tabs"
            && let Some((pos, width)) = app.ui.tabs_panel.place.take()
        {
            w = w.current_pos(pos).min_width(width).max_width(width);
        }
        let r = w.show(ctx, |ui| {
            // Header strip (drag it to move the panel): name and close.
            let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width().max(200.0), 24.0), Sense::hover());
            ui.painter().rect_filled(strip, 0.0, t.panel_darker);
            crate::rtl::paint(ui.painter(), strip.min + vec2(10.0, 12.0), egui::Align2::LEFT_CENTER, &label, semibold(12.0), t.text_strong);
            let close = egui::Rect::from_min_size(egui::pos2(strip.max.x - 22.0, strip.min.y + 3.0), vec2(18.0, 18.0));
            if ui
                .interact(close, ui.scope_id().with("fclose"), Sense::click())
                .on_hover_ui(|ui| {
                    crate::rtl::label(ui, crate::i18n::tr(&app.ui.language, "Close"));
                })
                .clicked()
            {
                open = false;
            }
            ui.painter().text(close.center(), egui::Align2::CENTER_CENTER, "×", egui::FontId::proportional(15.0), t.text_dim);
            egui::Frame::NONE.inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                scrolled_body(app, ui, &id, ctx.content_rect().height() - 160.0);
            });
        });
        // Remember where it was left.
        if let Some(r) = r
            && let Some(f) = app.ui.floating.iter_mut().find(|(p, _)| *p == id)
        {
            f.1 = [r.response.rect.min.x, r.response.rect.min.y];
        }
        if !open {
            app.ui.floating.retain(|(p, _)| *p != id);
        }
    }
}