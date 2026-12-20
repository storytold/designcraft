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

/// The open list's topmost row named `name` (a family, or a style of an opened family): the list is a tree of
/// families with their styles.
fn row<S>(h: &Harness<'_, S>, name: &str) -> Option<egui::Rect> {
    h.query_all_by(|n| n.role() == egui::accesskit::Role::TreeItem && n.label().as_deref() == Some(name))
        .map(|n| n.rect())
        .min_by(|a, b| a.min.y.total_cmp(&b.min.y))
}

/// The open font list's area.
fn list_area<S>(h: &Harness<'_, S>) -> Option<egui::Rect> {
    h.query_by(|n| n.role() == egui::accesskit::Role::ListBox && n.label().as_deref() == Some("Fonts")).map(|n| n.rect())
}

/// [`row`] scrolled fully into the open list's view with the mouse wheel: the list draws only the rows in view.
fn scrolled_to<S>(h: &mut Harness<'_, S>, name: &str) -> Option<egui::Rect> {
    for _ in 0..60 {
        let list = list_area(h)?;
        if let Some(at) = row(h, name).filter(|at| list.contains_rect(*at)) {
            return Some(at);
        }
        h.event(egui::Event::PointerMoved(list.center()));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -40.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(2);
    }
    row(h, name)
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
    let style = scrolled_to(&mut h, "Bold Italic").expect("its styles are listed");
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
    // Reopened without a search: Source Sans 3 is the list's first row.
    open_menu(&mut h, "Source Sans 3", "");
    let first = h
        .query_all_by(|n| n.role() == egui::accesskit::Role::TreeItem)
        .min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
        .and_then(|n| n.accesskit_node().label());
    assert_eq!(first.as_deref(), Some("Source Sans 3"), "the first row");
}

/// In a Japanese interface a font field lists the Japanese fonts first, above the other families, although the one
/// here sorts last by name.
#[test]
fn a_japanese_interface_lists_the_japanese_fonts_first() {
    use designcraft_fonts::testing::{font_with, with_code_pages};
    // English names only, so the list needs no CJK glyphs; the JIS code page makes it a Japanese font.
    const FAMILY: &str = "Zz DC Japanese Interface Test";
    // A Latin family that sorts before it and is not the current one, whose row the list may keep out of order.
    const LATIN: &str = "Source Sans 3";
    let latin: Vec<char> = ('A'..='Z').chain('a'..='z').collect();
    designcraft_fonts::FontDb::global().add_font(with_code_pages(font_with(FAMILY, &latin).unwrap(), 1 << 17, 0).unwrap());
    let (mut h, _) = typing();
    h.state_mut().app.ui.language = "ja".into();
    h.run_steps(2);
    open_menu(&mut h, designcraft_fonts::DEFAULT_FAMILY, "");
    settle(&mut h);
    let list = list_area(&h).expect("the list is open");
    let wheel = |h: &mut Harness<'static, Window>, dy: f32| {
        h.event(egui::Event::PointerMoved(list.center()));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, dy),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(2);
    };
    // The list opens at the current family; read its families in order from the top, scrolling down, as it draws only
    // the rows in view.
    for _ in 0..10 {
        wheel(&mut h, 10_000.0);
    }
    let mut order: Vec<String> = Vec::new();
    for _ in 0..400 {
        let mut rows: Vec<(f32, String)> = h
            .query_all_by(|n| n.role() == egui::accesskit::Role::TreeItem)
            .filter(|n| list.contains_rect(n.rect()))
            .filter_map(|n| Some((n.rect().min.y, n.accesskit_node().label()?)))
            .collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, family) in rows {
            if !order.contains(&family) {
                order.push(family);
            }
        }
        if order.iter().any(|f| f == FAMILY) && order.iter().any(|f| f == LATIN) {
            break;
        }
        wheel(&mut h, -40.0);
    }
    let at = |family: &str| order.iter().position(|f| f == family);
    assert!(at(FAMILY).is_some_and(|jp| at(LATIN).is_some_and(|latin| jp < latin)), "the Japanese font lists above {LATIN}: {order:?}");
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
    assert!(
        h.query_all_by(|n| n.role() == egui::accesskit::Role::TreeItem && n.label().is_some_and(|l| !l.to_lowercase().contains("source sans")))
            .next()
            .is_some(),
        "the search starts over"
    );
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

/// The font list's filter chips.
const FILTER_CHIPS: [&str; 12] = [
    "Show favorite fonts",
    "Recently Added",
    "Any Kind",
    "Serif",
    "Slab Serif",
    "Sans Serif",
    "Script",
    "Monospace",
    "Handwritten",
    "Blackletter",
    "Decorative",
    "Show variable fonts",
];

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
        let list = list_area(&h).expect("the list opened");
        let rows = h
            .query_all_by(|n| n.role() == egui::accesskit::Role::TreeItem)
            .map(|n| n.rect())
            .filter(|r| list.contains(r.center()))
            .reduce(|a, b| a.union(b))
            .expect("the open list shows its rows");
        // The list hangs under its filters, whose chips can be wider than the rows.
        let filters = h
            .query_all_by(|n| n.role() == egui::accesskit::Role::Button && n.label().is_some_and(|l| FILTER_CHIPS.contains(&l.as_str())))
            .map(|n| n.rect())
            .reduce(|a, b| a.union(b))
            .expect("the filters are shown");
        geometry.push((at, rows.union(filters)));
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(!list_open(&h), "Escape closes the list");
    }
    for (at, popup) in &geometry {
        assert!(popup.width() >= 350.0 && popup.width() <= size.x / 2.0, "the list stays a dropdown's width: {geometry:?}");
        assert!(popup.left() <= at.center().x && popup.right() >= at.center().x, "the list stays on its field: {geometry:?}");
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

/// The text's font after opening `family` to its styles in the Control bar's font list and picking its named instance
/// SemiBold: (family, style).
fn pick_named_instance(family: &str) -> (Option<String>, Option<String>) {
    let (mut h, _) = typing();
    open_menu(&mut h, designcraft_fonts::DEFAULT_FAMILY, family);
    let at = h.get_by_label(&format!("Expand {family}")).rect().center();
    click_at(&mut h, at);
    let at = scrolled_to(&mut h, "SemiBold").expect("the named instance is listed");
    click_at(&mut h, at.center());
    let attrs = h.state_mut().app.run("type.selectionAttrs", json!({})).unwrap();
    let attr = |key: &str| attrs["chars"][key].as_str().map(str::to_owned);
    (attr("fontFamily"), attr("fontStyle"))
}

/// Catalogs the font file at `path` as an installed font, without loading it.
fn catalog_installed(path: &std::path::Path) {
    craft_font_catalog::Catalog::global().add_file(path, craft_font_catalog::Source::App, &craft_font_catalog::Limits::default()).unwrap();
}

#[test]
#[ignore = "requires the pinned Bricolage fixture; see docs/testing-variable-fonts.md"]
fn cold_family_menu_contains_named_instances() {
    let path = std::path::PathBuf::from(std::env::var_os("DESIGNCRAFT_TEST_VARIABLE_FONT").expect("set DESIGNCRAFT_TEST_VARIABLE_FONT"));
    let family = "Bricolage Grotesque";
    // Catalogued from its file, not loaded: the list reads its named instances from the catalog.
    catalog_installed(&path);
    assert_eq!(pick_named_instance(family), (Some(family.to_owned()), Some("SemiBold".to_owned())));
}

#[test]
fn family_menu_selects_a_synthetic_named_instance() {
    let family = "Synthetic Menu Wiring";
    designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::variable_font(family).unwrap());
    assert_eq!(pick_named_instance(family), (Some(family.to_owned()), Some("SemiBold".to_owned())));
}

#[test]
fn a_catalogued_font_not_yet_loaded_offers_its_named_instances() {
    let dir = tempfile::tempdir().unwrap();
    let family = "Synthetic Unloaded Menu";
    let path = dir.path().join("variable.ttf");
    std::fs::write(&path, designcraft_fonts::testing::variable_font(family).unwrap()).unwrap();
    // Catalogued from its file, never loaded by the font database: its styles are its default style alone.
    catalog_installed(&path);
    let app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert_eq!(crate::panels::fonts(&app).styles(family), ["Regular"], "the font is catalogued but not loaded");
    assert_eq!(pick_named_instance(family), (Some(family.to_owned()), Some("SemiBold".to_owned())));
    // The style fields list it too.
    assert!(crate::panels::fonts(&app).styles(family).iter().any(|s| s == "SemiBold"), "the font's styles list the instance");
}
