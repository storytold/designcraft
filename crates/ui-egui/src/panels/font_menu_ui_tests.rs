use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use crate::test_window::{self, Window, click_at};

/// The Type tool's selection over a new text frame's text, with the Control bar on. Returns the
/// story.
fn typing() -> (Harness<'static, Window>, u64) {
    typing_in("Advanced")
}

/// [`typing`] in the workspace `name`.
fn typing_in(name: &str) -> (Harness<'static, Window>, u64) {
    typing_on(name, vec2(1440.0, 900.0), false)
}

/// [`typing_in`] a window of `size`, with the macOS window chrome (the native menu bar and the
/// title bar inside the window) when `mac`.
fn typing_on(name: &str, size: egui::Vec2, mac: bool) -> (Harness<'static, Window>, u64) {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("window.workspace", json!({ "name": name })).unwrap();
    app.native_menu = mac;
    app.integrated_titlebar = mac;
    let mut h = test_window::open(app, size);
    let app = &mut h.state_mut().app;
    let r = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Hello", "caret": true})).unwrap();
    app.run("tool.select", json!({"tool": "type"})).unwrap();
    app.run("text.select", json!({"story": r["story"], "anchor": 0, "focus": 5})).unwrap();
    h.run_steps(4);
    (h, r["story"].as_u64().unwrap())
}

fn story_text(h: &mut Harness<'static, Window>, story: u64) -> String {
    h.state_mut().app.run("story.get", json!({"story": story})).unwrap()["text"].as_str().unwrap().to_string()
}

/// The font fields showing `family`, top to bottom.
fn fields(h: &Harness<'static, Window>, family: &str) -> Vec<egui::Rect> {
    let mut r: Vec<egui::Rect> =
        h.query_all_by(|n| n.role() == egui::accesskit::Role::ComboBox && n.value().as_deref() == Some(family)).map(|n| n.rect()).collect();
    r.sort_by(|a, b| a.min.y.total_cmp(&b.min.y).then(a.min.x.total_cmp(&b.min.x)));
    r
}

/// The Control bar's font field (the topmost), showing `family`.
fn field(h: &Harness<'static, Window>, family: &str) -> egui::Rect {
    *fields(h, family).first().unwrap_or_else(|| panic!("a font field shows {family}"))
}

/// The text in the focused font field: what was typed to search.
fn search(h: &Harness<'static, Window>) -> String {
    h.get_by(|n| n.role() == egui::accesskit::Role::ComboBox && n.is_focused()).value().unwrap_or_default()
}

/// Whether a font field has the keyboard.
fn field_focused(h: &Harness<'static, Window>) -> bool {
    h.query_by(|n| n.role() == egui::accesskit::Role::ComboBox && n.is_focused()).is_some()
}

/// Whether a font list is open: its family rows each have a favourite star.
fn list_open(h: &Harness<'static, Window>) -> bool {
    h.query_all_by(|n| n.label().is_some_and(|l| l.starts_with("Favorite "))).next().is_some()
}

/// The open list's row for `family`.
fn row(h: &Harness<'static, Window>, family: &str) -> Option<egui::Rect> {
    h.query_all_by(|n| n.role() == egui::accesskit::Role::ListBoxOption && n.label().as_deref() == Some(family))
        .map(|n| n.rect())
        .min_by(|a, b| a.min.y.total_cmp(&b.min.y))
}

fn family(h: &mut Harness<'static, Window>) -> String {
    h.state_mut().app.run("type.selectionAttrs", json!({})).unwrap()["chars"]["fontFamily"].as_str().unwrap().to_string()
}

/// Run the list until the filters' font information is read (it says so meanwhile).
fn settle(h: &mut Harness<'static, Window>) {
    for _ in 0..3000 {
        if h.query_by_label("Font information is loading.").is_none() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run_steps(1);
    }
    panic!("the font information was never read");
}

/// Open the Control bar's font list (its field showing `family`) and search for `query`.
fn open_menu(h: &mut Harness<'static, Window>, family: &str, query: &str) {
    let at = field(h, family);
    click_at(h, at.center());
    if !query.is_empty() {
        h.event(egui::Event::Text(query.into()));
    }
    h.run_steps(4);
}

#[test]
fn a_family_opens_to_its_styles_and_a_style_is_picked() {
    let (mut h, _) = typing();
    let serif = designcraft_fonts::DEFAULT_FAMILY;
    open_menu(&mut h, serif, "serif 4");
    // The disclosure before the name opens the family; the list stays open.
    {
        let at = h.get_by_label(&format!("Expand {serif}")).rect().center();
        click_at(&mut h, at);
    }
    let style = row(&h, "Bold Italic").expect("its styles are listed");
    click_at(&mut h, style.center());
    let attrs = h.state_mut().app.run("type.selectionAttrs", json!({})).unwrap();
    assert_eq!((attrs["chars"]["fontFamily"].as_str(), attrs["chars"]["fontStyle"].as_str()), (Some(serif), Some("Bold Italic")));
    assert!(!list_open(&h), "picking closes the list");
}

#[test]
fn picked_fonts_come_first_as_recently_used() {
    let (mut h, _) = typing();
    open_menu(&mut h, designcraft_fonts::DEFAULT_FAMILY, "source sans");
    {
        let at = row(&h, "Source Sans 3").expect("Source Sans 3 is listed").center();
        click_at(&mut h, at);
    }
    assert_eq!(h.state().app.session.prefs.recent_fonts, ["Source Sans 3"]);
    // Reopened without a search: Source Sans 3 is the first row, under the Recently Used heading, and listed again in its
    // place.
    open_menu(&mut h, "Source Sans 3", "");
    let heading = h.get_by_label("Recently Used Fonts").rect();
    let recent = row(&h, "Source Sans 3").expect("Source Sans 3 is listed");
    assert!(
        recent.min.y >= heading.max.y - 0.5 && recent.min.y - heading.max.y < 40.0,
        "the first row, under the heading: {recent:?} vs {heading:?}"
    );
}

#[test]
fn the_class_filter_and_similar_fonts_narrow_the_list() {
    let (mut h, _) = typing();
    let serif = designcraft_fonts::DEFAULT_FAMILY;
    open_menu(&mut h, serif, "");
    {
        let at = h.get_by_label("Monospace").rect().center();
        click_at(&mut h, at);
    }
    settle(&mut h);
    assert!(row(&h, "JetBrains Mono").is_some(), "a monospaced family is listed");
    assert!(row(&h, serif).is_none(), "a serif isn't");
    // Back to every class, then fonts like the serif: it leads, other serifs follow, no sans.
    {
        let at = h.get_by_label("Any Kind").rect().center();
        click_at(&mut h, at);
    }
    h.event(egui::Event::Text("serif 4".into()));
    h.run_steps(4);
    let at = row(&h, serif).expect("the serif is listed");
    h.hover_at(at.center());
    h.run_steps(2);
    {
        let at = h.get_by_label(&format!("Show fonts similar to {serif}")).rect().center();
        click_at(&mut h, at);
    }
    settle(&mut h);
    assert!(h.query_by_label(&format!("≈ {serif}")).is_some(), "the list says what it is similar to");
    assert!(row(&h, "Source Sans 3").is_none() && row(&h, "JetBrains Mono").is_none(), "other classes aren't similar");
    assert!(row(&h, serif).is_some());
}

#[test]
fn every_font_field_reports_as_a_combo_box_showing_the_family() {
    let (h, _) = typing();
    let shown = fields(&h, designcraft_fonts::DEFAULT_FAMILY);
    // The Control bar's, and the hand-placed ones (Properties, the Contextual Task Bar).
    assert!(shown.len() >= 2, "{shown:?}");
}

#[test]
fn typing_in_the_font_menu_searches_and_never_reaches_the_story() {
    let (mut h, story) = typing();
    let serif = designcraft_fonts::DEFAULT_FAMILY;
    let before = story_text(&mut h, story);
    let at = field(&h, serif);
    click_at(&mut h, at.center());
    assert!(field_focused(&h) && list_open(&h), "the field takes the keyboard and opens its list");
    h.event(egui::Event::Text("source sans".into()));
    h.run_steps(4);
    assert_eq!(search(&h), "source sans");
    assert_eq!(story_text(&mut h, story), before, "the typing went to the search, not the story");
    assert!(row(&h, "Source Sans 3").is_some(), "a match is listed");
    assert!(row(&h, serif).is_none(), "families that don't match aren't");
    // ↓ and Return pick the match and close the list.
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(family(&mut h), "Source Sans 3");
    assert_eq!(story_text(&mut h, story), before);
    assert!(!list_open(&h), "the list closed");
    // Reopened, the list holds every family again.
    let at = field(&h, "Source Sans 3");
    click_at(&mut h, at.center());
    assert!(row(&h, serif).is_some(), "the search starts over");
    // A click on a family picks it.
    h.event(egui::Event::Text("serif 4".into()));
    h.run_steps(4);
    assert_eq!(search(&h), "serif 4", "typing replaces the family shown");
    let at = row(&h, serif).expect("the serif is listed");
    click_at(&mut h, at.center());
    assert_eq!(family(&mut h), serif);
    // A star marks a favourite and keeps the list open.
    let at = field(&h, serif);
    click_at(&mut h, at.center());
    h.event(egui::Event::Text("serif 4".into()));
    h.run_steps(4);
    {
        let at = h.get_by_label(&format!("Favorite {serif}")).rect().center();
        click_at(&mut h, at);
    }
    assert!(h.state().app.session.prefs.favorite_fonts.iter().any(|f| f == serif));
    assert!(list_open(&h), "the list stays open");
    assert_eq!(search(&h), "serif 4", "the search stays");
    // Escape closes the list and leaves the text as it was.
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!list_open(&h), "the list closed");
    assert_eq!(story_text(&mut h, story), before);
    assert_eq!(family(&mut h), serif);
    assert!(h.state().app.session.active().unwrap().selection.text.is_some(), "the text is still selected");
}

/// Opens the font list of the field at `at`, types, checks the list lists only the matches, then picks the first with ↓
/// and Return.
fn search_in_menu(h: &mut Harness<'static, Window>, at: egui::Rect, what: &str) {
    click_at(h, at.center());
    assert!(field_focused(h) && list_open(h), "{what}: the field takes the keyboard and opens its list");
    h.event(egui::Event::Text("SOURCE SA".into()));
    h.run_steps(4);
    assert_eq!(search(h), "SOURCE SA", "{what}: the typing went to the search");
    assert!(row(h, "Source Sans 3").is_some(), "{what}: a match is listed");
    assert!(row(h, designcraft_fonts::DEFAULT_FAMILY).is_none(), "{what}: families that don't match aren't");
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(!list_open(h), "{what}: the list closed");
}

/// A font list hangs from its field, rather than spreading across the work surface.
#[test]
fn font_popups_stay_bounded_and_anchored_to_each_text_selection_field() {
    let size = vec2(1440.0, 900.0);
    let (mut h, _) = typing_on("Essentials", size, true);
    h.state_mut().app.ui.control_bar = true;
    h.run_steps(4);
    let family = designcraft_fonts::DEFAULT_FAMILY;
    let anchors = fields(&h, family);
    assert_eq!(anchors.len(), 3, "Control bar, Contextual Task Bar and Properties fields");
    let mut geometry = Vec::new();
    for at in anchors {
        click_at(&mut h, at.center());
        h.run_steps(4);
        let rows = h
            .query_all_by(|n| n.role() == egui::accesskit::Role::ListBoxOption)
            .map(|n| n.rect())
            .reduce(|a, b| a.union(b))
            .expect("the open list shows its rows");
        geometry.push((at, rows));
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(!list_open(&h), "Escape closes the list");
    }
    for (at, rows) in &geometry {
        assert!(rows.width() <= size.x / 2.0, "the list stays a dropdown's width: {geometry:?}");
        assert!(rows.left() <= at.center().x && rows.right() >= at.center().x, "the list stays on its field: {geometry:?}");
    }
}

/// Every font field over selected text (Control bar, Contextual Task Bar, Properties ›
/// Character, Character panel) searches, in the workspaces that show them and in a small
/// window with the macOS window chrome.
#[test]
fn every_font_field_searches_in_every_workspace() {
    // Control bar, Contextual Task Bar and Properties fields (Essentials has no Control bar), and in Essentials the
    // Character panel's, opened below Layers.
    for (name, size, mac, panel, shown) in [
        ("Advanced", vec2(1440.0, 900.0), false, None, 3),
        ("Book", vec2(1440.0, 900.0), false, None, 3),
        ("Essentials", vec2(1440.0, 900.0), false, Some("character"), 3),
        ("Printing and Proofing", vec2(900.0, 560.0), true, None, 3),
    ] {
        let (mut h, story) = typing_on(name, size, mac);
        if let Some(panel) = panel {
            h.state_mut().app.run("window.panel", json!({"panel": panel})).unwrap();
            h.run_steps(4);
        }
        let name = &format!("{name} {size:?} {panel:?}");
        let before = story_text(&mut h, story);
        let count = fields(&h, designcraft_fonts::DEFAULT_FAMILY).len();
        assert_eq!(count, shown, "{name}: the font fields are shown");
        for k in 0..count {
            h.state_mut().app.run("type.char", json!({"attrs": {"fontFamily": designcraft_fonts::DEFAULT_FAMILY}})).unwrap();
            h.run_steps(4);
            // A short Properties group scrolls to the field.
            let mut nodes: Vec<_> = h
                .query_all_by(|n| n.role() == egui::accesskit::Role::ComboBox && n.value().as_deref() == Some(designcraft_fonts::DEFAULT_FAMILY))
                .collect();
            nodes.sort_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y).then(a.rect().min.x.total_cmp(&b.rect().min.x)));
            if let Some(node) = nodes.get(k) {
                node.scroll_to_me();
            }
            h.run_steps(4);
            let at = fields(&h, designcraft_fonts::DEFAULT_FAMILY)[k];
            search_in_menu(&mut h, at, &format!("{name}, field {k}"));
            assert_eq!(family(&mut h), "Source Sans 3", "{name}, field {k}");
            assert_eq!(story_text(&mut h, story), before, "{name}, field {k}");
        }
    }
}

/// The font fields away from the text: the Glyphs panel, Paragraph Style Options › Basic
/// Character Formats and Find/Replace Font's Replace With.
#[test]
fn font_fields_in_panels_and_dialogs_search() {
    let paragraph = json!({"name": designcraft_doc::BASIC_PARAGRAPH, "section": "chars"});
    for (what, panel, dialog, shown) in [
        ("Glyphs", Some("glyphs"), None, designcraft_fonts::DEFAULT_FAMILY),
        ("Paragraph Style Options", None, Some(("paragraphStyleOptions", paragraph)), designcraft_fonts::DEFAULT_FAMILY),
        ("Find/Replace Font", None, Some(("findFont", json!({"toFamily": designcraft_fonts::DEFAULT_FAMILY}))), designcraft_fonts::DEFAULT_FAMILY),
    ] {
        let app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let mut h = test_window::open(app, vec2(1440.0, 900.0));
        let dialog_id = dialog.as_ref().map(|(id, _)| id.to_string());
        if let Some(panel) = panel {
            h.state_mut().app.run("window.panel", json!({"panel": panel})).unwrap();
        }
        h.state_mut().app.ui.dialog = dialog.map(|(id, fields)| crate::dialogs::Dialog::new(id, fields));
        h.run_steps(4);
        let at = *fields(&h, shown).first().unwrap_or_else(|| panic!("{what}: the font field is shown"));
        search_in_menu(&mut h, at, what);
        assert_eq!(h.state().app.ui.dialog.as_ref().map(|d| d.id.clone()), dialog_id, "{what}: Return in the list leaves the dialog open");
        assert!(!fields(&h, "Source Sans 3").is_empty(), "{what}: the field shows the family picked");
        // Escape closes the list only.
        let at = fields(&h, "Source Sans 3")[0];
        click_at(&mut h, at.center());
        assert!(list_open(&h), "{what}: the list opened");
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(!list_open(&h), "{what}: Escape closed the list");
        assert_eq!(h.state().app.ui.dialog.as_ref().map(|d| d.id.clone()), dialog_id, "{what}: Escape in the list leaves the dialog open");
    }
}

/// A font field alone in a window, over `app`; the state keeps the last pick.
fn lone_field(app: crate::DesignApp, family: &'static str) -> Harness<'static, (crate::DesignApp, Option<crate::panels::FontPick>)> {
    Harness::builder()
        .with_context_setup(|ctx| {
            crate::theme::install_fonts(ctx, "");
        })
        .with_size(vec2(1000.0, 800.0))
        .build_ui_state(
            move |ui, state: &mut (crate::DesignApp, Option<crate::panels::FontPick>)| {
                if let Some(pick) = crate::panels::font_combo(&mut state.0, ui, "lone_font_field", family, vec2(300.0, 24.0)) {
                    state.1 = Some(pick);
                }
            },
            (app, None),
        )
}

/// Opens `family` to its styles in a [`lone_field`] and picks its named instance SemiBold.
fn pick_named_instance(h: &mut Harness<'static, (crate::DesignApp, Option<crate::panels::FontPick>)>, family: &str) {
    h.run_steps(3);
    h.get_by(|n| n.role() == egui::accesskit::Role::ComboBox).click();
    h.run_steps(3);
    h.event(egui::Event::Text(family.into()));
    h.run_steps(3);
    h.get_by_label(&format!("Expand {family}")).click();
    h.run_steps(3);
    h.query_all_by_label("SemiBold")
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::ListBoxOption)
        .expect("the named instance is listed")
        .click();
    h.run_steps(3);
}

#[test]
#[ignore = "requires the pinned Bricolage fixture; see docs/testing-variable-fonts.md"]
fn cold_family_menu_contains_named_instances() {
    let path = std::path::PathBuf::from(std::env::var_os("DESIGNCRAFT_TEST_VARIABLE_FONT").expect("set DESIGNCRAFT_TEST_VARIABLE_FONT"));
    let family = "Bricolage Grotesque";
    // Catalogued from its file, not loaded: the list reads its named instances from the catalog.
    craft_font_catalog::Catalog::global().add_file(&path, craft_font_catalog::Source::User, &craft_font_catalog::Limits::default()).unwrap();
    let mut h = lone_field(crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default()), family);
    pick_named_instance(&mut h, family);
    let pick = h.state().1.as_ref().expect("a style row was picked");
    assert_eq!((pick.family.as_str(), pick.style.as_deref()), (family, Some("SemiBold")));
}

#[test]
fn family_menu_selects_a_synthetic_named_instance() {
    let family = "Synthetic Menu Wiring";
    designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::variable_font(family).unwrap());
    let mut h = lone_field(crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default()), family);
    pick_named_instance(&mut h, family);
    let pick = h.state().1.as_ref().expect("the font field picked a style");
    assert_eq!((pick.family.as_str(), pick.style.as_deref()), (family, Some("SemiBold")));
}

#[test]
fn a_catalogued_font_not_yet_loaded_offers_its_named_instances() {
    let dir = tempfile::tempdir().unwrap();
    let family = "Synthetic Cold Menu";
    let path = dir.path().join("variable.ttf");
    std::fs::write(&path, designcraft_fonts::testing::variable_font(family).unwrap()).unwrap();
    // Catalogued from its file, never loaded by the font database.
    craft_font_catalog::Catalog::global().add_file(&path, craft_font_catalog::Source::User, &craft_font_catalog::Limits::default()).unwrap();
    let mut h = lone_field(crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default()), family);
    pick_named_instance(&mut h, family);
    let pick = h.state().1.clone().expect("the named instance of a font not yet loaded was picked");
    assert_eq!((pick.family.as_str(), pick.style.as_deref()), (family, Some("SemiBold")));
    // The style fields list it too.
    assert!(crate::panels::fonts(&h.state().0).styles(family).iter().any(|s| s == "SemiBold"), "the font's styles list the instance");
}
