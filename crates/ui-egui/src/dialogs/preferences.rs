//! Preferences in the library's preferences window (`PreferencesWindow`): the page list, the search and each page's
//! options. Each page draws over the `Dialog` draft, and OK and Cancel go through the dialog's `confirm` and `cancel`,
//! so validation, the saved settings and Cancel's return to the language and colour theme the dialog opened with are
//! the existing controller's. Interface Language and Color Theme take effect at once.

use craft_behavior::{EditEvents, Value as Bindable};
use craft_theme::{Rgba, Srgba};
use craft_ui::patterns::preferences::{
    PageSpec, PrefValue, PreferencesDraft, PreferencesMode, PreferencesModel, PreferencesState, PreferencesWindow,
};
use craft_ui_widgets::choice::{Checkbox, Radio, RadioGroup, Swatch};
use craft_ui_widgets::contract::{Bind, Entry, Gap, Politeness, Props as _, Show as _, ShowContainer as _, announce};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::form::Field;
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::runtime::env::{WordsOverride, with_env};
use craft_ui_widgets::runtime::overlay::Backdrop;
use craft_ui_widgets::style::TypeRole;
use craft_ui_widgets::text::{HexField, NumberField, StepArrows, TextField};
use craft_ui_widgets::value_drag::Slider;
use designcraft_geom::Unit;
use egui::Ui;
use serde_json::{Map, Value, json};

use super::Dialog;
use crate::DesignApp;

/// The size the window opens at: as wide as the dialog has always been, and as tall as its scrolling body and chrome.
const SIZE: egui::Vec2 = egui::vec2(650.0, 590.0);

/// One page of Preferences: its place in the page list, its search words, how it draws, and what it loads into and
/// applies from the draft beyond what `app.preferences` and the dialog's OK do for every page.
pub(crate) struct Section {
    pub id: &'static str,
    /// The English label, the translation key.
    pub label: &'static str,
    /// English control labels and synonyms that find the page in the search.
    pub keywords: &'static [&'static str],
    pub show: fn(&mut DesignApp, &mut Ui, &mut Dialog),
    /// Adds the page's own draft keys, after `preferences_draft` has built the rest.
    pub load: Option<fn(&DesignApp, Source, &mut Map<String, Value>)>,
    /// Adds the page's own changes to `Apply`, after the dialog's checks and before anything changes.
    pub apply: Option<fn(&mut DesignApp, &Dialog, &mut Apply) -> Result<(), String>>,
    /// The draft keys, or "prefix." prefixes, Reset Section sets back to their factory values.
    pub fields: &'static [&'static str],
    pub shown: fn(&DesignApp, &Dialog) -> bool,
}

impl Section {
    /// Whether Reset Section on this page sets the draft key `key` back.
    pub fn owns(&self, key: &str) -> bool {
        self.fields.iter().any(|&field| key == field || (field.ends_with('.') && key.starts_with(field)))
    }
}

/// The draft key that says Reset Section ran on page `page`: with no document open, OK saves that page's untouched
/// new-document settings as the factory ones, and an untouched Show CJK or Right-to-Left Features follows the language.
pub(crate) fn reset_key(page: &str) -> String {
    format!("reset.{page}")
}

/// The Type settings whose factory value is to follow the interface language.
pub(crate) const FOLLOW_LANGUAGE: [&str; 2] = ["cjkFeatures", "rtlFeatures"];

/// Where a draft's values come from: the app as it is, or the factory values (Reset Section).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Source {
    Current,
    Defaults,
}

/// What the pages' `apply` adds to the dialog's OK. Each map is merged into the call OK makes anyway, so one check
/// covers everything before anything changes; a key a page sets wins over the same key set for every page.
#[derive(Default)]
pub(crate) struct Apply {
    /// Merged into `prefs.set`.
    pub prefs: Map<String, Value>,
    /// Merged into `document.preferences`, or with no document open into the new-document defaults.
    pub document: Map<String, Value>,
    /// Sent as one `window.preferences`.
    pub ui: Map<String, Value>,
    /// Commands run in order after the rest.
    pub then: Vec<(String, Value)>,
}

fn always(_: &DesignApp, _: &Dialog) -> bool {
    true
}

/// A page whose load and apply are the dialog's own.
const fn page(
    id: &'static str,
    label: &'static str,
    keywords: &'static [&'static str],
    show: fn(&mut DesignApp, &mut Ui, &mut Dialog),
    fields: &'static [&'static str],
) -> Section {
    Section { id, label, keywords, show, load: None, apply: None, fields, shown: always }
}

/// Every Preferences page in list order. The list is the same with and without a document: with none, the document's
/// own settings are the ones new documents start with.
pub(crate) const SECTIONS: &[Section] = &[
    page(
        "general",
        "General",
        &[
            "Interface Language",
            "Language",
            "When Scaling",
            "Include Stroke Weight",
            "Transform",
            "Dimensions Include Stroke Weight",
            "Transformations are Totals",
            "Page Numbering",
            "Absolute Numbering (instead of Section Numbering)",
        ],
        general,
        &["scaleStrokes", "dimensionsIncludeStroke", "transformationsAreTotals", "absolutePageNumbers"],
    ),
    page(
        "interface",
        "Interface",
        &[
            "Appearance",
            "Color Theme",
            "Theme",
            "Dark",
            "Light",
            "Panels",
            "Tools Panel:",
            "Single Column",
            "Double Column",
            "Control Panel:",
            "Dock at Top",
            "Dock at Bottom",
        ],
        interface,
        &["toolsColumns", "controlBarDock"],
    ),
    page(
        "uiScaling",
        "UI Scaling",
        &["UI Size:", "Zoom", "Panels", "Auto-Collapse Iconic Panels"],
        ui_scaling,
        &["uiScale", "autoCollapseIconicPanels"],
    ),
    page("quickApply", "Quick Apply", &["Quick Apply Lists", "Styles", "Commands"], quick_apply_page, &["quickApply."]),
    page(
        "type",
        "Type",
        &[
            "Type Options",
            "Use Typographer's Quotes",
            "Quotes",
            "Show Font Names in English",
            "Show CJK Features",
            "Show Right-to-Left Features",
            "Smart Text Reflow",
            "Add and remove pages as the primary text frame's story grows and shrinks",
        ],
        type_page,
        &["typographersQuotes", "showFontNamesInEnglish", "cjkFeatures", "rtlFeatures", "smartTextReflow"],
    ),
    page("advancedType", "Advanced Type", &["Character Settings", "Superscript:", "Subscript:", "Size", "Position"], advanced_type_page, &["adv."]),
    page(
        "composition",
        "Composition",
        &[
            "Highlight",
            "Keep Violations",
            "H&J Violations",
            "Custom Tracking/Kerning",
            "Substituted Fonts",
            "Missing Glyphs",
            "Draw Missing Glyphs from Fallback Fonts",
            "Justification",
            "Word Spacing below Minimum:",
        ],
        composition_page,
        &["highlightKeeps", "highlightHj", "highlightCustomTracking", "highlightSubstitutedFonts", "glyphFallback", "flexibleWordSpacing"],
    ),
    page(
        "units",
        "Units & Increments",
        &[
            "Ruler Units",
            "Origin:",
            "Spread",
            "Page",
            "Spine",
            "Horizontal:",
            "Vertical:",
            "Measurement",
            "Keyboard Increments",
            "Cursor Key:",
            "Kerning/Tracking:",
        ],
        units_page,
        &["rulerOrigin", "horizontalUnits", "verticalUnits", "keyboardIncrement", "kerningIncrement"],
    ),
    page(
        "grids",
        "Grids",
        &[
            "Baseline Grid",
            "Color:",
            "Start:",
            "Relative To:",
            "Top of Page",
            "Top Margin",
            "Increment Every:",
            "View Threshold:",
            "Document Grid",
            "Horizontal Gridline Every:",
            "Vertical Gridline Every:",
            "Subdivisions:",
            "Grids in Back",
        ],
        grids_page,
        &["bg.", "grid."],
    ),
    page(
        "guides",
        "Guides & Pasteboard",
        &[
            "Color",
            "Guide Color",
            "Margins:",
            "Columns:",
            "Bleed:",
            "Slug:",
            "Pasteboard Options",
            "Horizontal Margins:",
            "Vertical Margins:",
            "Smart Guides",
            "Align to Object Edges",
            "Align to Object Centers",
            "Smart Dimensions",
            "Smart Spacing",
            "Snap to Zone",
        ],
        guides_page,
        &["marginColor", "columnColor", "bleedColor", "slugColor", "pasteboard.", "snap."],
    ),
    // The user words belong to the document and aren't reset.
    page(
        "dictionary",
        "Dictionary",
        &["User Dictionary (this document)", "Words, one per line:", "Hyphenation Exceptions", "Compose Using:"],
        dictionary_page,
        &["composeUsing"],
    ),
    page("spelling", "Spelling", &["Dynamic Spelling", "Enable Dynamic Spelling (underline misspelled words)"], spelling, &["dynamicSpelling"]),
    page(
        "autocorrect",
        "Autocorrect",
        &["Enable Autocorrect", "Misspelled word → Correction (one per line):"],
        autocorrect_page,
        &["autocorrect", "autocorrectText"],
    ),
    page("notes", "Notes", &["Show Note Anchors in Layout View"], notes, &["showNoteAnchors"]),
    page("trackChanges", "Track Changes", &["Added Text (highlighted)", "Highlight"], track_changes, &["showAddedText"]),
    page("storyEditor", "Story Editor Display", &["Text Display Options", "Font Size:"], story_editor, &["storyEditorSize"]),
    page("display", "Display Performance", &["Default View:", "Fast", "Typical", "High Quality"], display, &["displayQuality"]),
    page(
        "black",
        "Appearance of Black",
        &[
            "Options for Black on RGB and Grayscale Devices",
            "On Screen:",
            "Display All Blacks Accurately",
            "Display All Blacks as Rich Black",
            "Printing / Exporting:",
            "Output All Blacks Accurately",
            "Output All Blacks as Rich Black",
            "Rich Black",
            "[Black] Overprint",
            "Overprint [Black] Swatch at 100%",
        ],
        black_page,
        &["richBlack", "richBlackOutput", "overprintBlack"],
    ),
    page(
        "files",
        "File Handling",
        &[
            "Document Recovery Data",
            "Save recovery data every:",
            "Number of Recent Items to Display:",
            "Links",
            "Create Links When Placing Text and Spreadsheet Files",
            "Relink Preserves Image Dimensions",
            "Default Relink Folder",
            "Find Missing Links When Opening",
            "Check Links When Opening Documents",
            "Saving",
            "Save documents as:",
            "DesignCraft (.designcraft)",
            "InDesign Markup (.idml)",
        ],
        files_page,
        &[
            "recoveryMinutes",
            "recentFilesMax",
            "linkTextFiles",
            "relinkPreservesDimensions",
            "relinkFolder",
            "findMissingLinks",
            "checkLinksOnOpen",
            "saveFormat",
        ],
    ),
    page(
        "clipboard",
        "Clipboard Handling",
        &["When Pasting from Other Applications", "Paste:", "Text and Formatting", "Text Only", "Paste tables", "Clipboard"],
        clipboard_page,
        &["clipboardPaste"],
    ),
    // The shared Agents page of the Craft apps, listed while this window takes agents. Without the suite's `AI-MCP` flag
    // it shows Let AI agents use this window, Allow Agent Control and Control Port; with it the launcher's rows (the
    // ArtCraft Launcher's switch decides; the page has no switch of its own). Its settings are saved as they change, so
    // Reset Section has nothing to set.
    Section {
        shown: agents_section_shown,
        ..page(
            "agents",
            "AI Agents",
            &["Let AI agents use this window", "Allow Agent Control", "Control Port", "MCP", "Automation"],
            agents_page,
            &[],
        )
    },
];

/// Whether Preferences lists the AI Agents page.
#[cfg(not(target_arch = "wasm32"))]
fn agents_section_shown(app: &DesignApp, _: &Dialog) -> bool {
    app.agents().is_some()
}

#[cfg(target_arch = "wasm32")]
fn agents_section_shown(_: &DesignApp, _: &Dialog) -> bool {
    false
}

/// The AI Agents section over the saved agent settings. A change runs `app.agentSettings`, which saves it where
/// `designcraft-cli mcp` reads it, at once: OK and Cancel don't apply to it, and the page says so.
#[cfg(not(target_arch = "wasm32"))]
fn agents_section(app: &mut DesignApp, ui: &mut Ui, lang: &str) {
    use craft_automation::agents::AgentSettings;
    use craft_automation::ui::agents::AgentsPage;
    use craft_ui::patterns::preferences::SettingsDraft;
    const KEY: &str = "agents";
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let Some(agents) = app.agents() else { return };
    let (settings, status, mcp_flag, consent) = (agents.settings().clone(), agents.status().clone(), agents.mcp_flag(), agents.consent());
    Text::new(tr("These settings are saved as you change them; Cancel doesn't undo them.")).shade(Shade::Muted).show(ui);
    if !mcp_flag {
        // DesignCraft's own consent, which lets agents in without the flag. Set only here, by the
        // person's own click, never by a command or by input the `--control` channel queued.
        let out = Checkbox::new(Bind::given(consent))
            .label(tr("Let AI agents use this window"))
            .id_salt(("preferences_check", "agents.connectAgents"))
            .show(ui);
        let synthetic = app.control_input();
        if let Some(next) = edited(out.events, consent)
            && let Some(Err(e)) = app.agents_mut().map(|agents| agents.set_consent(next, synthetic))
        {
            app.status(e);
        }
    }
    let mut draft = SettingsDraft::default();
    if draft.replace(&json!({ KEY: &settings })).is_err() {
        return;
    }
    let out = AgentsPage::new(KEY, &mut draft, &status).mcp_flag(mcp_flag).show(ui);
    if out.browsing.is_some() {
        // DesignCraft gives the shared page no file service yet: say so rather than do nothing.
        app.status(tr("Browse… isn't available on this page yet: type the folder's path."));
    }
    if !out.changed {
        return;
    }
    let Some(next) = draft.get::<AgentSettings>(KEY) else { return };
    let params = if mcp_flag {
        if next == settings {
            return;
        }
        json!({"controlPort": next.control_port, "readRoot": next.read_root, "writeRoot": next.write_root, "whenAppClosed": next.when_app_closed})
    } else {
        if next.allow_agent_control != settings.allow_agent_control {
            // Allow Agent Control, like the consent, is set only by the person's own click.
            let synthetic = app.control_input();
            if let Some(Err(e)) = app.agents_mut().map(|agents| agents.set_allow_agent_control(next.allow_agent_control, synthetic)) {
                app.status(e);
            }
            // A Control Port edit committed in the same frame (its field loses focus to the click)
            // is saved below rather than lost.
        }
        if next.control_port == settings.control_port {
            return;
        }
        json!({"controlPort": next.control_port})
    };
    if let Err(e) = app.run(crate::agents::SETTINGS_COMMAND, params) {
        app.status(e);
    }
}

#[cfg(target_arch = "wasm32")]
fn agents_section(_: &mut DesignApp, _: &mut Ui, _: &str) {}

/// The value after a control's `events`, when they changed `before`.
fn edited<T: Bindable>(events: EditEvents<T>, before: T) -> Option<T> {
    let mut next = before.clone();
    for event in events {
        event.apply(&mut next);
    }
    (next != before).then_some(next)
}

/// What the preferences window keeps with its draft between passes.
#[derive(Clone, Debug)]
pub(super) struct Shell {
    state: PreferencesState,
    /// The draft's fields when the window first showed it.
    opened: Map<String, Value>,
}

/// The draft's fields without the keys that say which page shows and what OK last refused.
fn settings(fields: &Map<String, Value>) -> Map<String, Value> {
    let mut fields = fields.clone();
    fields.remove("section");
    fields.remove("status");
    fields
}

/// The window's model: the shown pages over the `Dialog` draft `d`, and the app the pages, OK and Cancel act on.
struct Host<'a> {
    app: &'a mut DesignApp,
    d: Dialog,
    opened: Map<String, Value>,
    /// Each shown page with its translated label and its search words, translated and in English.
    pages: Vec<(&'static Section, String, String)>,
    /// The refusal the window's footer shows, which the page leaves out of its status line.
    footer: Option<String>,
    enabled: bool,
    /// OK applied the draft or Cancel dropped it: the dialog is closed.
    done: bool,
    /// What the live region says once the window has drawn, after Reset Section.
    announcement: Option<String>,
}

impl<'a> Host<'a> {
    fn new(app: &'a mut DesignApp, d: Dialog, opened: Map<String, Value>, footer: Option<String>, enabled: bool) -> Self {
        let lang = app.ui.language.clone();
        let pages = SECTIONS
            .iter()
            .filter(|section| (section.shown)(&*app, &d))
            .map(|section| {
                let keywords: Vec<&str> = section.keywords.iter().flat_map(|&word| [crate::i18n::tr(&lang, word), word]).collect();
                (section, crate::i18n::tr(&lang, section.label).to_owned(), keywords.join(" "))
            })
            .collect();
        Host { app, d, opened, pages, footer, enabled, done: false, announcement: None }
    }
}

impl PreferencesModel for Host<'_> {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        self.pages
            .iter()
            .map(|(section, label, keywords)| PageSpec::custom(section.id, label).keywords(keywords).resettable(!section.fields.is_empty()))
            .collect()
    }

    // Every page is the app's own (`custom_page`), so the window reports no row edits.
    fn set(&mut self, _: &str, _: PrefValue) {}

    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn custom_page(&mut self, ui: &mut Ui, page: &str) -> bool {
        let Some(section) = SECTIONS.iter().find(|section| section.id == page) else { return false };
        let before = self.d.fields.clone();
        // The groups are spaced apart as the page has always had them.
        Stack::new().id_salt(("preferences_options", section.id)).fill_width().gap(Gap::Section).show(ui, |ui, _| {
            (section.show)(self.app, ui, &mut self.d);
            if let Some(status) = self.d.fields.get("status").and_then(Value::as_str) {
                let status = crate::i18n::tr(&self.app.ui.language, status);
                if self.footer.as_deref() != Some(status) {
                    Text::new(status.to_owned()).shade(Shade::Muted).show(ui);
                }
            }
        });
        self.d.fields != before
    }

    /// Puts the factory values of the page's `fields` into the draft; nothing applies before OK. The rest of the draft
    /// keeps its values, the interface language, the Appearance group and the user dictionary words among them.
    fn reset_page(&mut self, page: &str) {
        let Some((section, label)) = self.pages.iter().find(|(section, ..)| section.id == page).map(|(section, label, _)| (*section, label.clone()))
        else {
            return;
        };
        let factory = crate::menus::run::preferences_draft(self.app, Source::Defaults);
        for (key, value) in factory {
            if section.owns(&key) {
                // The language can change before OK, so a box that follows the language remembers the value the reset
                // gave it: left at that value, it still follows the language at OK.
                if FOLLOW_LANGUAGE.contains(&key.as_str()) {
                    self.d.fields.insert(format!("{key}.reset"), value.clone());
                }
                self.d.fields.insert(key, value);
            }
        }
        self.d.fields.insert(reset_key(page), json!(true));
        let said = crate::i18n::tr(&self.app.ui.language, "{page} reset to defaults. Press OK to keep it.");
        self.announcement = Some(said.replace("{page}", &label));
    }
}

impl PreferencesDraft for Host<'_> {
    fn differs(&self) -> bool {
        settings(&self.d.fields) != settings(&self.opened)
    }

    fn apply(&mut self) -> Result<(), String> {
        // A disabled app takes no OK through its dialog: the draft stays, and the window shows again in the next pass.
        if !self.enabled {
            return Ok(());
        }
        self.app.ui.dialog = Some(self.d.clone());
        match super::confirm(self.app) {
            Ok(_) => {
                self.done = true;
                Ok(())
            }
            Err(e) => {
                // `confirm` puts a draft back when it refused it before changing anything. A refusal it doesn't put
                // back came after some settings were saved, which Cancel couldn't undo: the dialog closes with the
                // message in the status line.
                match self.app.ui.dialog.take().filter(|d| d.id == "preferences") {
                    Some(d) => {
                        self.d = d;
                        self.app.ui.dialog = Some(self.d.clone());
                        Err(crate::i18n::tr(&self.app.ui.language, &e).to_owned())
                    }
                    None => {
                        self.app.status(e);
                        self.done = true;
                        Ok(())
                    }
                }
            }
        }
    }

    fn cancel(&mut self) {
        if !self.enabled {
            return;
        }
        self.app.ui.dialog = Some(self.d.clone());
        super::cancel(self.app);
        self.done = true;
    }
}

/// Shows Preferences in the library's preferences window, in an OS window of its own where there are such windows,
/// then keeps the draft or, once OK or Cancel answered it, leaves the dialog closed. `enabled` is the enabled state of
/// the app's Ui the dialog belongs to.
///
/// The picked page is the draft's `section`, so `app.preferences` and the control channel can name it. The language
/// the window reads is the app's, which a pick on General changes at once, so the window follows it in the next pass.
pub(crate) fn show(app: &mut DesignApp, ctx: &egui::Context, enabled: bool) {
    let Some(mut d) = app.ui.dialog.clone() else { return };
    let fresh = || Shell { state: PreferencesState::default(), opened: d.fields.clone() };
    let Shell { mut state, opened } = d.preferences.take().map_or_else(fresh, |shell| *shell);
    let section = d.s("section");
    state.selected.clone_from(&section);
    let title = super::dialog_title(app, &d);
    let own = super::framework::own_windows(app);
    let opening = super::framework::opening(ctx, &d.id);
    let words = crate::framework_host::words(&app.ui.language);
    let footer = state.error.clone();
    let mut host = Host::new(app, d, opened, footer, enabled);
    // The area only gives the window a parent: the window mounts its own modal layer. Its id takes the opening, so each
    // opening starts in the middle of the main window, as the app's other dialogs do.
    egui::Area::new(egui::Id::unique(("preferences_window_host", opening))).order(egui::Order::Foreground).show(ctx, |ui| {
        with_env(
            ui,
            |env| env.words = Some(WordsOverride::Replace(words)),
            |ui| {
                if !enabled {
                    ui.disable();
                }
                let window = PreferencesWindow::new(Bind::bound(&mut state))
                    .title(title)
                    .mode(PreferencesMode::Staged)
                    .hide_apply()
                    .size(SIZE)
                    .automation_key("preferences")
                    .backdrop(Backdrop::None);
                let window = if own { window } else { window.embedded() };
                let _ = window.show(ui, &mut host);
            },
        );
    });
    let Host { app, mut d, opened, done, announcement, .. } = host;
    if let Some(said) = announcement {
        announce(ctx, said, Politeness::Polite);
    }
    if done {
        if app.ui.dialog.is_none() {
            super::framework::closed(ctx);
        }
        return;
    }
    if state.selected != section {
        d.fields.insert("section".into(), json!(state.selected));
    }
    d.preferences = Some(Box::new(Shell { state, opened }));
    app.ui.dialog = Some(d);
}

/// The line that says whose settings a page's document settings are: the open document's, or with none open the ones
/// new documents start with. It is plain text before the controls, so a screen reader reads it first.
fn scope(ui: &mut Ui, d: &Dialog, lang: &str) {
    let line = if d.b("defaults") { "No document is open: these settings apply to new documents." } else { "These settings apply to this document." };
    Text::new(crate::i18n::tr(lang, line).to_owned()).shade(Shade::Muted).show(ui);
}

fn ui_scaling(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_owned();
    group(ui, &tr("UI Scaling"), |ui| {
        slider(ui, d, "uiScale", &tr("UI Size:"), Range { default: 100.0, min: 50.0, max: 200.0, step: 5.0 }, "%");
    });
    group(ui, &tr("Panels"), |ui| check(ui, d, "autoCollapseIconicPanels", &tr("Auto-Collapse Iconic Panels")));
}

fn quick_apply_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    quick_apply(ui, d, &app.ui.language);
}

fn type_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    type_options(ui, d, &app.ui.language);
}

fn advanced_type_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    scope(ui, d, &app.ui.language);
    advanced_type(ui, d, &app.ui.language);
}

fn composition_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    composition(ui, d, &app.ui.language);
}

fn units_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    scope(ui, d, &app.ui.language);
    units(ui, d, &app.ui.language);
}

fn grids_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    scope(ui, d, &app.ui.language);
    grids(ui, d, &app.ui.language);
}

fn guides_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    scope(ui, d, &app.ui.language);
    guides(ui, d, &app.ui.language);
}

fn dictionary_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    dictionary(ui, d, &app.ui.language);
}

fn spelling(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_owned();
    group(ui, &tr("Dynamic Spelling"), |ui| {
        check(ui, d, "dynamicSpelling", &tr("Enable Dynamic Spelling (underline misspelled words)"));
    });
}

fn autocorrect_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    autocorrect(ui, d, &app.ui.language);
}

fn notes(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_owned();
    group(ui, &tr("Options"), |ui| check(ui, d, "showNoteAnchors", &tr("Show Note Anchors in Layout View")));
}

fn track_changes(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_owned();
    group(ui, &tr("Show"), |ui| check(ui, d, "showAddedText", &tr("Added Text (highlighted)")));
}

fn story_editor(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_owned();
    group(ui, &tr("Text Display Options"), |ui| {
        slider(ui, d, "storyEditorSize", &tr("Font Size:"), Range { default: 14.0, min: 8.0, max: 36.0, step: 1.0 }, " pt");
    });
}

fn display(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    group(ui, &tr("Options"), |ui| {
        let choices = [("fast", "Fast"), ("typical", "Typical"), ("high", "High Quality")];
        // An unknown quality shows as High Quality, as the native field does.
        let cur = d.s("displayQuality");
        let held = if matches!(cur.as_str(), "fast" | "typical") { cur } else { "high".to_owned() };
        choose_text(ui, d, "displayQuality", &tr("Default View:"), &held, &choices, &lang);
    });
}

fn black_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    black(ui, d, &app.ui.language);
}

fn files_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    files(ui, d, &app.ui.language);
}

fn clipboard_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    clipboard(ui, d, &app.ui.language);
}

fn agents_page(app: &mut DesignApp, ui: &mut Ui, _: &mut Dialog) {
    let lang = app.ui.language.clone();
    agents_section(app, ui, &lang);
}

/// A heading over a group of options, in the strong body weight the native window's semibold headings had.
fn heading(ui: &mut Ui, text: &str) {
    Text::new(text.to_owned()).role(TypeRole::BodyStrong).show(ui);
}

/// A group of options under its heading: the heading and its options keep the row gap, and the pane's section gap
/// sets the groups apart.
fn group(ui: &mut Ui, title: &str, mut body: impl FnMut(&mut Ui)) {
    Stack::new().id_salt(("preferences_group", title.to_owned())).show(ui, |ui, _| {
        heading(ui, title);
        body(ui);
    });
}

/// A check box over the boolean `key`.
fn check(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str) {
    let on = d.b(key);
    let out = Checkbox::new(Bind::given(on)).label(label.to_owned()).id_salt(("preferences_check", key.to_owned())).show(ui);
    if let Some(next) = edited(out.events, on) {
        d.fields.insert(key.into(), Value::Bool(next));
    }
}

/// A text field named `label` over the text `key`: the draft holds what is typed, and OK reads and checks it.
fn text_field(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str) {
    let current = d.s(key);
    let out =
        TextField::new(label.to_owned(), Bind::given(current.clone())).id_salt(("preferences_text", key.to_owned())).limit(None::<usize>).show(ui);
    if let Some(next) = edited(out.events, current) {
        d.fields.insert(key.into(), Value::String(next));
    }
}

/// [`text_field`] with its caption before it and `after` (a unit) after it, on one row.
fn labelled_text(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, after: Option<&str>) {
    Row::new().id_salt(("preferences_text_row", key.to_owned())).show(ui, |ui, _| {
        Field::new(label.to_owned()).id_salt(("preferences_text_field", key.to_owned())).show(ui, |ui, _| text_field(ui, d, key, label));
        if let Some(after) = after {
            Text::new(after.to_owned()).show(ui);
        }
    });
}

/// A multi-line text field of `lines` lines over the text `key`.
fn multiline(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, lines: usize) {
    let current = d.s(key);
    let out = TextField::new(label.to_owned(), Bind::given(current.clone()))
        .id_salt(("preferences_lines", key.to_owned()))
        .lines(lines)
        .max_lines(lines)
        .limit(None::<usize>)
        .show(ui);
    if let Some(next) = edited(out.events, current) {
        d.fields.insert(key.into(), Value::String(next));
    }
}

/// A select named `label` over the text `key`, among `choices` (value and caption, translated here), showing `held`.
fn choose_text(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, held: &str, choices: &[(&'static str, &str)], lang: &str) {
    let entries: Vec<Entry<&'static str>> = choices.iter().map(|(v, l)| Entry::new(*v, crate::i18n::tr(lang, l).to_owned())).collect();
    let current = choices.iter().map(|(v, _)| *v).find(|v| *v == held).unwrap_or(choices[0].0);
    Field::new(label.to_owned()).id_salt(("preferences_choice_field", key.to_owned())).show(ui, |ui, _| {
        let out = Select::new(label.to_owned(), Bind::given(current), &entries).id_salt(("preferences_choice", key.to_owned())).show(ui);
        if let Some(next) = edited(out.events, current) {
            d.fields.insert(key.into(), json!(next));
        }
    });
}

/// A boolean `key` shown as a choice between two captions (Appearance of Black), named `label`.
fn choose_bool(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, captions: [&str; 2], lang: &str) {
    let entries = [Entry::new(false, crate::i18n::tr(lang, captions[0]).to_owned()), Entry::new(true, crate::i18n::tr(lang, captions[1]).to_owned())];
    let current = d.b(key);
    Field::new(label.to_owned()).id_salt(("preferences_bool_field", key.to_owned())).show(ui, |ui, _| {
        let out = Select::new(label.to_owned(), Bind::given(current), &entries).id_salt(("preferences_bool", key.to_owned())).show(ui);
        if let Some(next) = edited(out.events, current) {
            d.fields.insert(key.into(), json!(next));
        }
    });
}

/// A number's default (while the draft has none), its range and its step.
#[derive(Clone, Copy)]
struct Range {
    default: f64,
    min: f64,
    max: f64,
    step: f64,
}

/// A slider named `label` over the number `key`, with its value and `suffix` after it.
fn slider(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, range: Range, suffix: &str) {
    let value = d.n(key).unwrap_or(range.default);
    Row::new().id_salt(("preferences_slider_row", key.to_owned())).show(ui, |ui, _| {
        Field::new(label.to_owned()).id_salt(("preferences_slider_field", key.to_owned())).show(ui, |ui, _| {
            let shown = format!("{value}{suffix}");
            let out = Slider::new(Bind::given(value), range.min..=range.max)
                .label(label.to_owned())
                .step(range.step)
                .value_text(shown)
                .id_salt(("preferences_slider", key.to_owned()))
                .show(ui);
            if let Some(next) = edited(out.events, value) {
                d.fields.insert(key.into(), json!(next));
            }
        });
        Text::new(format!("{value}{suffix}")).show(ui);
    });
}

/// A number field named `label` over the number `key`, written with at most `decimals`, with `suffix` after it.
fn number(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, range: Range, decimals: usize, suffix: Option<&str>) {
    let value = d.n(key).filter(|v| v.is_finite()).unwrap_or(range.default);
    Row::new().id_salt(("preferences_number_row", key.to_owned())).show(ui, |ui, _| {
        Field::new(label.to_owned()).id_salt(("preferences_number_field", key.to_owned())).show(ui, |ui, _| {
            let field = NumberField::new(label.to_owned(), Bind::given(Some(value)))
                .id_salt(("preferences_number", key.to_owned()))
                .range(range.min..=range.max)
                .step(range.step)
                .step_arrows(StepArrows::Leading)
                .commit_decimals(decimals);
            let out = field.show(ui);
            if let Some(Some(next)) = edited(out.edit.events, Some(value)).filter(|v| v.is_some_and(f64::is_finite)) {
                // A count is a whole number ("20", not "20.0").
                let next = if decimals == 0 { next.round() } else { next };
                d.fields.insert(key.into(), json!(next));
            }
        });
        if let Some(suffix) = suffix {
            Text::new(suffix.to_owned()).show(ui);
        }
    });
}

/// A colour field over the `[r, g, b]` key: the colour, and its hex digits to type.
fn color(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str) {
    let rgb: [u8; 3] = d.fields.get(key).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or([128, 128, 128]);
    let current = Rgba::rgb(rgb[0], rgb[1], rgb[2]);
    Row::new().id_salt(("preferences_color_row", key.to_owned())).show(ui, |ui, _| {
        let well = Srgba::rgb(f32::from(rgb[0]) / 255.0, f32::from(rgb[1]) / 255.0, f32::from(rgb[2]) / 255.0);
        Swatch::new(label.to_owned(), well).id_salt(("preferences_color_well", key.to_owned())).show(ui);
        Field::new(label.to_owned()).side(HexField::hash_label()).id_salt(("preferences_color_field", key.to_owned())).show(ui, |ui, _| {
            let out = HexField::hex(label.to_owned(), Bind::given(current)).id_salt(("preferences_color", key.to_owned())).show(ui);
            if let Some(next) = edited(out.events, current) {
                let [r, g, b, _] = next.0;
                d.fields.insert(key.into(), json!([r, g, b]));
            }
        });
    });
}

/// General: Interface Language (each language by its own name), then When Scaling, Transform and Page Numbering.
fn general(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    group(ui, &tr("Interface Language"), |ui| {
        let languages = crate::i18n::picker_languages();
        let entries: Vec<Entry<&'static str>> = languages.iter().map(|(code, name)| Entry::new(*code, (*name).to_owned())).collect();
        let current = languages.iter().map(|(code, _)| *code).find(|code| *code == app.ui.language).unwrap_or("");
        let out = Select::new(tr("Interface Language"), Bind::given(current), &entries).id_salt("preferences_language").show(ui);
        // A pick takes effect at once, like any other app setting; Cancel goes back to the language it opened with.
        // A pick that took also clears a refusal's message, as the theme pick does, so the window's footer drops it.
        if let Some(code) = edited(out.events, current) {
            match app.run("app.language", json!({"lang": code})) {
                Ok(_) => {
                    d.fields.remove("status");
                }
                Err(e) => {
                    d.fields.insert("status".into(), json!(e));
                }
            }
        }
    });
    group(ui, &tr("When Scaling"), |ui| check(ui, d, "scaleStrokes", &tr("Include Stroke Weight")));
    group(ui, &tr("Transform"), |ui| {
        check(ui, d, "dimensionsIncludeStroke", &tr("Dimensions Include Stroke Weight"));
        check(ui, d, "transformationsAreTotals", &tr("Transformations are Totals"));
    });
    group(ui, &tr("Page Numbering"), |ui| check(ui, d, "absolutePageNumbers", &tr("Absolute Numbering (instead of Section Numbering)")));
}

/// Interface: the suite's Appearance group (a pick shows at once; OK keeps it, Cancel goes back to what Preferences
/// opened with), then the Tools and Control panels' placement.
fn interface(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    group(ui, &tr("Appearance"), |ui| appearance(app, ui, d, &lang));
    group(ui, &tr("Panels"), |ui| {
        let columns = d.s("toolsColumns");
        choose_text(ui, d, "toolsColumns", &tr("Tools Panel:"), &columns, &[("single", "Single Column"), ("double", "Double Column")], &lang);
        let control_dock = d.s("controlBarDock");
        choose_text(ui, d, "controlBarDock", &tr("Control Panel:"), &control_dock, &[("top", "Dock at Top"), ("bottom", "Dock at Bottom")], &lang);
    });
}

/// Quick Apply: which lists Quick Apply searches.
fn quick_apply(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    group(ui, &tr("Quick Apply Lists"), |ui| {
        for kind in crate::menus::QuickType::ALL {
            check(ui, d, &format!("quickApply.{}", kind.key()), &tr(kind.label()));
        }
    });
}

/// The suite's Appearance group. Its edits go into the appearance draft ([`AppearanceDraft`](craft_theme_store::AppearanceDraft)),
/// which the app shows at once; OK writes it and Cancel drops it. Import Theme…, Remove… and favourites change the
/// suite's library at once.
fn appearance(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, lang: &str) {
    use craft_theme::variant::Tone;
    use craft_ui::patterns::preferences::appearance::AppearanceGroup;
    use craft_ui_widgets::notices::{Notice, NoticeAction, NoticeLayout};
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();

    let view = app.appearance.view(&app.ui.theme);
    let out = AppearanceGroup::new(&view, Bind::bound(app.appearance.draft_mut())).show(ui);
    if out.changed {
        app.appearance.draft_changed();
        d.fields.remove("status");
    }
    if let Some(action) = out.action {
        app.appearance.run(action);
    }

    // The suite's own news, under the rows.
    if app.appearance.client().conflict().is_some() {
        let out = Notice::new(Tone::Warn, tr("Another app changed the theme"))
            .layout(NoticeLayout::Inline)
            .action(NoticeAction::new(tr("Apply Mine")))
            .action(NoticeAction::new(tr("Dismiss")))
            .show(ui);
        match out.action {
            Some(0) => {
                if let Err(e) = app.run("window.appearanceApplyMine", json!({})) {
                    d.fields.insert("status".into(), json!(e));
                }
            }
            Some(_) => app.appearance.client_mut().dismiss(),
            None => {}
        }
    }
    if let Some((_, why)) = app.appearance.client().failure().cloned() {
        let out = Notice::new(Tone::Bad, format!("{}: {why}", tr("The theme couldn't be saved")))
            .layout(NoticeLayout::Inline)
            .action(NoticeAction::new(tr("Retry")))
            .action(NoticeAction::new(tr("Dismiss")))
            .show(ui);
        match out.action {
            Some(0) => app.appearance.client_mut().retry(),
            Some(_) => app.appearance.client_mut().dismiss(),
            None => {}
        }
    }
    for notice in app.appearance.look().notices.clone() {
        let text = match &notice {
            craft_theme::Fallback::UnknownTheme(id) => format!("{} {}", tr("This theme isn't available:"), id.as_str()),
            craft_theme::Fallback::OnlyVariant(_) => tr("The theme has only one variant, so it shows in both modes"),
            craft_theme::Fallback::SystemSilent => tr("The system doesn't say whether it is dark or light, so the dark theme shows"),
        };
        Notice::new(Tone::Info, text).layout(NoticeLayout::Inline).show(ui);
    }
}

fn dictionary(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    group(ui, &tr("User Dictionary (this document)"), |ui| {
        // The words are kept with each document, so there are none to edit for new documents.
        if d.b("defaults") {
            Text::new(tr("Open a document to edit its user dictionary.")).shade(Shade::Muted).show(ui);
            return;
        }
        Text::new(tr("Words, one per line:")).show(ui);
        multiline(ui, d, "userWords", &tr("Words, one per line:"), 8);
    });
    group(ui, &tr("Hyphenation Exceptions"), |ui| compose_using(ui, d, lang));
}

/// Compose Using: which hyphenation exception lists compose the document, applied on OK through
/// `document.preferences`. The draft holds the document's choice; with no document open there is
/// nothing to choose for.
///
/// This build loads no user dictionaries, so User Dictionary alone would compose with no
/// exceptions: it is offered only to a document that already uses it (set through automation),
/// so OK keeps its value.
fn compose_using(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    const CHOICES: &[(&str, &str)] = &[("document", "Document"), ("both", "User Dictionary and Document")];
    const WITH_USER: &[(&str, &str)] = &[("userDictionary", "User Dictionary"), ("document", "Document"), ("both", "User Dictionary and Document")];
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let label = tr("Compose Using:");
    if d.fields.contains_key("composeUsing") {
        let held = d.s("composeUsing");
        let choices = if held == "userDictionary" || d.s("composeUsing.initial") == "userDictionary" { WITH_USER } else { CHOICES };
        choose_text(ui, d, "composeUsing", &label, &held, choices, lang);
        return;
    }
    let entries: Vec<Entry<&'static str>> = CHOICES.iter().map(|&(v, l)| Entry::new(v, tr(l))).collect();
    Field::new(label.clone()).id_salt("preferences_compose_using_field").show(ui, |ui, _| {
        Select::new(label.clone(), Bind::given("both"), &entries).id_salt("preferences_compose_using").enabled(false).show(ui);
    });
    Text::new(tr("Open a document to choose its word list")).shade(Shade::Muted).show(ui);
}

fn autocorrect(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    group(ui, &tr("Options"), |ui| {
        check(ui, d, "autocorrect", &tr("Enable Autocorrect"));
        let label = tr("Misspelled word → Correction (one per line):");
        Text::new(label.clone()).show(ui);
        multiline(ui, d, "autocorrectText", &label, 8);
    });
}

/// File Handling: how often recovery data is saved, how many recent items show, and how links are made, relinked and
/// checked.
fn files(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    group(ui, &tr("Document Recovery Data"), |ui| {
        number(ui, d, "recoveryMinutes", &tr("Save recovery data every:"), Range { default: 0.5, min: 0.1, max: 60.0, step: 0.1 }, 1, Some("min"));
        let recent = Range { default: 20.0, min: 0.0, max: f64::from(designcraft_engine::MAX_RECENT_FILES), step: 1.0 };
        number(ui, d, "recentFilesMax", &tr("Number of Recent Items to Display:"), recent, 0, None);
    });
    group(ui, &tr("Links"), |ui| {
        check(ui, d, "linkTextFiles", &tr("Create Links When Placing Text and Spreadsheet Files"));
        check(ui, d, "relinkPreservesDimensions", &tr("Relink Preserves Image Dimensions"));
        let relink_folder = d.s("relinkFolder");
        choose_text(
            ui,
            d,
            "relinkFolder",
            &tr("Default Relink Folder"),
            &relink_folder,
            &[("original", "Folder of the Original Link"), ("recent", "Most Recent Folder"), ("document", "Document Folder")],
            lang,
        );
        let find_missing = d.s("findMissingLinks");
        choose_text(
            ui,
            d,
            "findMissingLinks",
            &tr("Find Missing Links When Opening"),
            &find_missing,
            &[("auto", "Find and Relink Automatically"), ("ask", "Ask First"), ("off", "Don't Search")],
            lang,
        );
        check(ui, d, "checkLinksOnOpen", &tr("Check Links When Opening Documents"));
    });
    group(ui, &tr("Saving"), |ui| {
        let save_format = d.s("saveFormat");
        choose_text(
            ui,
            d,
            "saveFormat",
            &tr("Save documents as:"),
            &save_format,
            &[("designcraft", "DesignCraft (.designcraft)"), ("idml", "InDesign Markup (.idml)")],
            lang,
        );
        Text::new(tr("InDesign Markup: new documents are saved as .idml, and an opened .idml file is saved back to itself."))
            .shade(Shade::Muted)
            .show(ui);
    });
}

/// Clipboard Handling: whether content from other applications pastes with its formatting or as plain text.
fn clipboard(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    group(ui, &tr("When Pasting from Other Applications"), |ui| {
        // Anything but Text Only shows as the default, Text and Formatting.
        let current: &'static str = if d.s("clipboardPaste") == "textOnly" { "textOnly" } else { "formatted" };
        Row::new().id_salt("preferences_clipboard_paste_row").show(ui, |ui, _| {
            Text::new(tr("Paste:")).show(ui);
            let shown = RadioGroup::new(tr("Paste"), Bind::given(current)).id_salt("preferences_clipboard_paste").show(ui, |ui, _| {
                Stack::new().id_salt("preferences_clipboard_paste_choices").show(ui, |ui, _| {
                    Radio::new("formatted").label(tr("Text and Formatting")).show(ui);
                    Radio::new("textOnly").label(tr("Text Only")).show(ui);
                });
            });
            if let Some(next) = edited(shown.output.events, current) {
                d.fields.insert("clipboardPaste".into(), json!(next));
            }
        });
        Text::new(tr(
            "Text Only pastes tables from other applications as tab-separated text, which can fill selected table cells or be converted with Table › Convert Text to Table.",
        ))
        .shade(Shade::Muted)
        .show(ui);
    });
}

fn type_options(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    group(ui, &tr("Type Options"), |ui| {
        check(ui, d, "typographersQuotes", &tr("Use Typographer's Quotes"));
        check(ui, d, "showFontNamesInEnglish", &tr("Show Font Names in English"));
        check(ui, d, "cjkFeatures", &tr("Show CJK Features"));
        check(ui, d, "rtlFeatures", &tr("Show Right-to-Left Features"));
    });
    group(ui, &tr("Smart Text Reflow"), |ui| {
        check(ui, d, "smartTextReflow", &tr("Add and remove pages as the primary text frame's story grows and shrinks"));
    });
}

fn composition(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    group(ui, &tr("Highlight"), |ui| {
        check(ui, d, "highlightKeeps", &tr("Keep Violations"));
        check(ui, d, "highlightHj", &tr("H&J Violations"));
        check(ui, d, "highlightCustomTracking", &tr("Custom Tracking/Kerning"));
        check(ui, d, "highlightSubstitutedFonts", &tr("Substituted Fonts"));
    });
    if d.fields.contains_key("glyphFallback") {
        // Only this row is the document's: the scope line sits over it, not over the page.
        scope(ui, d, lang);
        group(ui, &tr("Missing Glyphs"), |ui| check(ui, d, "glyphFallback", &tr("Draw Missing Glyphs from Fallback Fonts")));
    }
    // Shown only when the dialog was opened with the setting: OK then leaves the document's setting as it was.
    if d.fields.contains_key("flexibleWordSpacing") {
        group(ui, &tr("Justification"), |ui| {
            let held = d.s("flexibleWordSpacing");
            choose_text(
                ui,
                d,
                "flexibleWordSpacing",
                &tr("Word Spacing below Minimum:"),
                &held,
                &[("false", "Never (strict)"), ("true", "When it avoids a very loose line (InDesign-compatible)")],
                lang,
            );
            Text::new(tr(
                "InDesign squeezes word spaces below the Minimum when the alternative is a much looser line. Choose InDesign-compatible to match line breaks in files from InDesign.",
            ))
            .role(TypeRole::Caption)
            .show(ui);
        });
    }
}

/// Advanced Type: the superscript and subscript size and position, in percent.
fn advanced_type(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    group(ui, &tr("Character Settings"), |ui| {
        for (k, l) in [("superscript", "Superscript:"), ("subscript", "Subscript:")] {
            Row::new().id_salt(("preferences_advanced", k)).show(ui, |ui, _| {
                Text::new(tr(l)).show(ui);
                for f in ["Size", "Position"] {
                    // Each field is named by its row and its column: "Superscript: Size".
                    let name = format!("{} {}", tr(l), tr(f));
                    labelled_text(ui, d, &format!("adv.{k}{f}"), &name, Some("%"));
                }
            });
        }
    });
}

/// Appearance of Black: on screen and for output, all blacks accurately or as rich black; [Black] Overprint.
fn black(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    group(ui, &tr("Options for Black on RGB and Grayscale Devices"), |ui| {
        choose_bool(ui, d, "richBlack", &tr("On Screen:"), ["Display All Blacks Accurately", "Display All Blacks as Rich Black"], lang);
        choose_bool(
            ui,
            d,
            "richBlackOutput",
            &tr("Printing / Exporting:"),
            ["Output All Blacks Accurately", "Output All Blacks as Rich Black"],
            lang,
        );
    });
    if d.fields.contains_key("overprintBlack") {
        // Only this group is the document's: the scope line sits over it, not over the page.
        scope(ui, d, lang);
        group(ui, &tr("[Black] Overprint"), |ui| check(ui, d, "overprintBlack", &tr("Overprint [Black] Swatch at 100%")));
    }
}

/// Grids: the baseline grid and the document grid.
fn grids(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    group(ui, &tr("Baseline Grid"), |ui| {
        color(ui, d, "bg.color", &tr("Color:"));
        labelled_text(ui, d, "bg.start", &tr("Start:"), None);
        let relative = if d.s("bg.relativeTo") == "topMargin" { "topMargin" } else { "topOfPage" };
        choose_text(ui, d, "bg.relativeTo", &tr("Relative To:"), relative, &[("topOfPage", "Top of Page"), ("topMargin", "Top Margin")], lang);
        labelled_text(ui, d, "bg.increment", &tr("Increment Every:"), None);
        labelled_text(ui, d, "bg.viewThreshold", &tr("View Threshold:"), Some("%"));
    });
    group(ui, &tr("Document Grid"), |ui| {
        color(ui, d, "grid.color", &tr("Color:"));
        labelled_text(ui, d, "grid.horizontal", &tr("Horizontal Gridline Every:"), None);
        labelled_text(ui, d, "grid.vertical", &tr("Vertical Gridline Every:"), None);
        labelled_text(ui, d, "grid.subdivisions", &tr("Subdivisions:"), None);
        check(ui, d, "grid.inBack", &tr("Grids in Back"));
    });
}

/// Guides & Pasteboard: the guide colours, the pasteboard margins and the smart guides.
fn guides(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    group(ui, &tr("Color"), |ui| {
        for (k, l) in [("marginColor", "Margins:"), ("columnColor", "Columns:"), ("bleedColor", "Bleed:"), ("slugColor", "Slug:")] {
            color(ui, d, k, &tr(l));
        }
    });
    group(ui, &tr("Pasteboard Options"), |ui| {
        labelled_text(ui, d, "pasteboard.h", &tr("Horizontal Margins:"), None);
        labelled_text(ui, d, "pasteboard.v", &tr("Vertical Margins:"), None);
        check(ui, d, "snap.alignEdges", &tr("Align to Object Edges"));
        check(ui, d, "snap.alignCenters", &tr("Align to Object Centers"));
        check(ui, d, "snap.dimensions", &tr("Smart Dimensions"));
        check(ui, d, "snap.spacing", &tr("Smart Spacing"));
        number(ui, d, "snap.zone", &tr("Snap to Zone"), Range { default: 4.0, min: 0.0, max: 1000.0, step: 0.1 }, 2, None);
    });
}

/// Units & Increments: the ruler origin and units, and the keyboard increments.
fn units(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    group(ui, &tr("Ruler Units"), |ui| {
        let origin = d.fields.get("rulerOrigin").and_then(Value::as_str).unwrap_or("spread").to_owned();
        choose_text(ui, d, "rulerOrigin", &tr("Origin:"), &origin, &[("spread", "Spread"), ("page", "Page"), ("spine", "Spine")], lang);
        let entries: Vec<Entry<Unit>> = Unit::ALL.iter().map(|u| Entry::new(*u, tr(u.label()))).collect();
        for (key, label) in [("horizontalUnits", "Horizontal:"), ("verticalUnits", "Vertical:")] {
            let current: Unit = d.fields.get(key).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
            let label = tr(label);
            Field::new(label.clone()).id_salt(("preferences_unit_field", key)).show(ui, |ui, _| {
                let out = Select::new(label.clone(), Bind::given(current), &entries).id_salt(("preferences_unit", key)).show(ui);
                if let Some(next) = edited(out.events, current) {
                    d.fields.insert(key.into(), json!(next));
                }
            });
        }
    });
    group(ui, &tr("Keyboard Increments"), |ui| {
        labelled_text(ui, d, "keyboardIncrement", &tr("Cursor Key:"), None);
        labelled_text(ui, d, "kerningIncrement", &tr("Kerning/Tracking:"), Some(&tr("/1000 em")));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton, accesskit::Role, vec2};
    use egui_kittest::{Harness, kittest::Queryable};

    type Window = Harness<'static, DesignApp>;

    /// An app with a document, its Preferences open on `section`.
    fn with_preferences(section: &str) -> DesignApp {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = String::new();
        app.run("file.new", json!({})).unwrap();
        app.run("app.preferences", json!({})).unwrap();
        app.ui.dialog.as_mut().unwrap().fields.insert("section".into(), json!(section));
        app
    }

    /// The app's dialog host with the framework installed, as the desktop shell runs it.
    fn open(app: DesignApp) -> Window {
        open_at(app, 1.0)
    }

    /// [`open`] on a display of `pixels_per_point`.
    fn open_at(mut app: DesignApp, pixels_per_point: f32) -> Window {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(1100.0, 900.0)).with_pixels_per_point(pixels_per_point).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                // The app brings the look up to the suite and the page's draft each frame (`app/frame.rs`).
                app.appearance.sync(&mut app.ui.theme, craft_theme::SystemAppearance::default());
                crate::dialogs::show(app, ui.ctx());
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        steps(&mut h, 3);
        h
    }

    fn event(h: &mut Window, event: Event) {
        let mut raw = std::mem::take(h.input_mut());
        raw.events.push(event);
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }

    fn steps(h: &mut Window, count: usize) {
        for _ in 0..count {
            let mut raw = std::mem::take(h.input_mut());
            let ctx = h.ctx.clone();
            h.state_mut().raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.step();
        }
    }

    fn key(h: &mut Window, key: Key) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
        steps(h, 3);
    }

    fn click_at(h: &mut Window, at: egui::Pos2) {
        event(h, Event::PointerMoved(at));
        for pressed in [true, false] {
            event(h, Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        steps(h, 3);
    }

    fn click(h: &mut Window, role: Role, label: &str) {
        let at = h.query_all_by_role_and_label(role, label).next().unwrap_or_else(|| panic!("no {role:?} named {label}")).rect().center();
        click_at(h, at);
    }

    /// Chooses `option` in the select named `label`: opens it, then clicks the listed entry.
    fn pick(h: &mut Window, label: &str, option: &str) {
        // A page taller than the window scrolls the select into view first.
        h.get_by_role_and_label(Role::ComboBox, label).scroll_to_me();
        steps(h, 2);
        click(h, Role::ComboBox, label);
        let at = h.query_all_by_label(option).last().unwrap_or_else(|| panic!("{option} is listed")).rect().center();
        click_at(h, at);
    }

    /// Types `text` over what the field named `label` holds, by real pointer and key events, then Tab commits it.
    fn type_into(h: &mut Window, label: &str, text: &str) {
        click(h, Role::TextInput, label);
        assert!(h.get_by_role_and_label(Role::TextInput, label).is_focused(), "a click focuses {label}");
        for pressed in [true, false] {
            event(h, Event::Key { key: Key::A, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND });
        }
        event(h, Event::Text(text.into()));
        event(h, Event::ModifiersChanged(Modifiers::NONE));
        key(h, Key::Tab);
    }

    fn shows(h: &Window, label: &str) -> bool {
        h.query_all_by_label(label).next().is_some()
    }

    fn dialog(h: &Window) -> &Dialog {
        h.state().ui.dialog.as_ref().expect("Preferences is open")
    }

    /// Preferences opens in the library's preferences window, with its search field over the page list.
    #[test]
    fn preferences_shows_in_the_preferences_window() {
        let h = open(with_preferences("general"));
        assert!(h.query_all_by_role(Role::Dialog).next().is_some(), "Preferences is open");
        assert!(shows(&h, "Search settings"), "the window has its search field");
    }

    #[test]
    fn the_section_list_shows_the_chosen_sections_options() {
        let mut h = open(with_preferences("general"));
        assert!(shows(&h, "Interface Language"), "General comes first");
        // The page list scrolls: pages below its fold are drawn once it is scrolled to the end.
        let labels: Vec<&str> = SECTIONS.iter().filter(|section| section.id != "agents").map(|section| section.label).collect();
        let at_top: Vec<usize> = labels.iter().map(|label| h.query_all_by_role_and_label(Role::ListItem, label).count()).collect();
        let first = h.get_by_role_and_label(Role::ListItem, labels[0]).rect().center();
        event(&mut h, Event::PointerMoved(first));
        event(
            &mut h,
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -10000.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        );
        steps(&mut h, 4);
        // A row can leave the drawn set once the list scrolls, so each page shows once at one of the two positions.
        for (label, top) in labels.iter().zip(at_top) {
            let scrolled = h.query_all_by_role_and_label(Role::ListItem, label).count();
            assert!(top <= 1 && scrolled <= 1, "{label} is listed at most once ({top} at the top, {scrolled} scrolled)");
            assert!(top == 1 || scrolled == 1, "{label} is listed");
        }
        event(&mut h, Event::PointerMoved(first));
        event(
            &mut h,
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, 10000.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        );
        steps(&mut h, 4);
        click(&mut h, Role::ListItem, "Units & Increments");
        assert_eq!(dialog(&h).s("section"), "units");
        assert!(shows(&h, "Ruler Units") && shows(&h, "Keyboard Increments"));
        assert!(!shows(&h, "When Scaling"), "only the chosen section shows");
        // Without a document the list is the same: the document pages set what new documents start with.
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = String::new();
        crate::menus::activate(&mut app, "app.preferences", &Value::Null);
        let h = open(app);
        assert!(h.query_by_role_and_label(Role::ListItem, "Grids").is_some(), "Grids set new documents' grids");
        assert!(h.query_by_role_and_label(Role::ListItem, "Units & Increments").is_some());
    }

    /// The theme list's "Built-in" heading under the pointer: the list gives every row its "More" button, revealed on
    /// hover, and a heading row declares no parts, so the hovered heading must not paint one (a debug assertion in
    /// `PaintUi::face_with`). The pointer comes in from the page's right edge, where its scroll bar is, at 2x.
    #[test]
    fn hovering_the_theme_lists_heading_paints_no_undeclared_part() {
        let mut h = open_at(with_preferences("interface"), 2.0);
        h.set_size(vec2(1100.0, 520.0));
        steps(&mut h, 4);
        let heading = h.query_all_by_label("Built-in").next().expect("the theme list's Built-in heading").rect();
        let dialog = h.query_all_by_role(Role::Dialog).next().expect("Preferences").rect();
        let mut x = dialog.right();
        while x > heading.left() {
            event(&mut h, Event::PointerMoved(egui::pos2(x, heading.center().y)));
            steps(&mut h, 1);
            x -= 4.0;
        }
    }

    #[test]
    fn a_check_box_edits_the_draft_and_ok_saves_it() {
        let mut h = open(with_preferences("general"));
        let before = h.state().session.prefs.scale_strokes;
        click(&mut h, Role::CheckBox, "Include Stroke Weight");
        assert_eq!(dialog(&h).b("scaleStrokes"), !before, "the draft holds the change");
        assert_eq!(h.state().session.prefs.scale_strokes, before, "nothing is saved before OK");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().session.prefs.scale_strokes, !before);
    }

    /// Composition › Word Spacing below Minimum shows the document's setting (strict for a new document), edits the draft
    /// and sets the document's setting on OK.
    #[test]
    fn word_spacing_below_minimum_shows_the_documents_setting_and_ok_sets_it() {
        let mut h = open(with_preferences("composition"));
        let flexible = |h: &Window| h.state().session.doc().unwrap().doc.settings.flexible_word_spacing;
        assert!(!flexible(&h), "a new document is strict");
        assert_eq!(dialog(&h).s("flexibleWordSpacing"), "false");
        pick(&mut h, "Word Spacing below Minimum:", "When it avoids a very loose line (InDesign-compatible)");
        assert_eq!(dialog(&h).s("flexibleWordSpacing"), "true", "the draft holds the change");
        assert!(!flexible(&h), "nothing is set before OK");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert!(flexible(&h));
    }

    /// Reset Section puts back the factory values of the shown page's settings only: after a reset on Grids and OK, the
    /// document's grid is the factory one, and a change made on General before the reset is saved.
    #[test]
    fn reset_section_restores_only_the_shown_pages_settings() {
        let mut h = open(with_preferences("general"));
        let scale = !h.state().session.prefs.scale_strokes;
        click(&mut h, Role::CheckBox, "Include Stroke Weight");
        click(&mut h, Role::ListItem, "Grids");
        let factory = designcraft_doc::DocSettings::default().grid.subdivisions;
        let subdivisions = factory + 2;
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("grid.subdivisions".into(), json!(subdivisions));
        steps(&mut h, 2);
        h.get_by_role_and_label(Role::Button, "Reset Section").scroll_to_me();
        steps(&mut h, 2);
        click(&mut h, Role::Button, "Reset Section");
        assert_ne!(dialog(&h).fields["grid.subdivisions"], json!(subdivisions), "the reset reaches the draft");
        assert_eq!(dialog(&h).b("scaleStrokes"), scale, "General's change stays in the draft");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().session.doc().unwrap().doc.settings.grid.subdivisions, factory, "Grids are factory");
        assert_eq!(h.state().session.prefs.scale_strokes, scale, "General keeps the change");
    }

    /// Reset Section on Type puts Show CJK Features back to following the interface language, not to a saved choice
    /// that happens to match the language now, also when the language changes between the reset and OK.
    #[test]
    fn reset_section_on_type_follows_the_language_again() {
        let mut app = with_preferences("type");
        app.ui.language = "en".into();
        app.run("prefs.set", json!({"cjkFeatures": true})).unwrap();
        app.run("app.preferences", json!({"section": "type"})).unwrap();
        let mut h = open(app);
        assert!(dialog(&h).b("cjkFeatures"), "the saved choice shows");
        h.get_by_role_and_label(Role::Button, "Reset Section").scroll_to_me();
        steps(&mut h, 2);
        click(&mut h, Role::Button, "Reset Section");
        // A language picked after the reset, before OK, doesn't turn the reset box into a saved choice.
        h.state_mut().ui.language = "ja".into();
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().session.prefs.cjk_features, None, "follows the language");
    }

    /// Quick Apply's lists have a page of their own, not the Interface page; OK saves a toggled one.
    #[test]
    fn the_quick_apply_page_holds_the_lists_and_ok_saves_a_toggle() {
        let h = open(with_preferences("interface"));
        assert!(!shows(&h, "Quick Apply Lists"), "Interface no longer lists them");
        let mut h = open(with_preferences("quickApply"));
        assert!(shows(&h, "Quick Apply Lists"));
        assert!(crate::menus::shown_types(&h.state().ui).contains(&crate::menus::QuickType::CellStyles));
        click(&mut h, Role::CheckBox, "Cell Styles");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert!(!crate::menus::shown_types(&h.state().ui).contains(&crate::menus::QuickType::CellStyles));
    }

    /// Picks the theme named `name` in the Appearance group's theme list.
    fn pick_theme(h: &mut Window, name: &str) {
        let at = h.query_all_by_label(name).last().unwrap_or_else(|| panic!("no theme row named {name}")).rect().center();
        click_at(h, at);
    }

    /// The Appearance group: a theme pick shows at once without a suite write, Cancel goes back; OK writes
    /// DesignCraft's own choice (Apply to starts on DesignCraft), or the suite's with All Apps.
    #[test]
    fn an_appearance_pick_shows_at_once_cancel_goes_back_and_ok_writes_the_app_or_the_suite_choice_with_the_tools_columns() {
        use craft_theme_store::Scope;
        let mut h = open(with_preferences("interface"));
        for label in ["Appearance", "Apply to", "All Apps", "Panels", "Tools Panel:"] {
            assert!(shows(&h, label), "{label}");
        }
        steps(&mut h, 3);
        let opened = h.state().appearance.look().theme.clone();
        let accepted = h.state().appearance.client().accepted().clone();
        let name = if opened.as_str() == "craft.graphite" { "Pro" } else { "Graphite" };
        pick_theme(&mut h, name);
        assert_ne!(h.state().appearance.look().theme, opened, "a pick shows at once");
        assert_eq!(h.state().appearance.client().accepted().suite, accepted.suite, "nothing reaches the suite before OK");
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
        steps(&mut h, 2);
        assert_eq!(h.state().appearance.look().theme, opened, "Cancel goes back to the theme Preferences opened with");

        let mut h = open(with_preferences("interface"));
        steps(&mut h, 3);
        pick_theme(&mut h, name);
        pick(&mut h, "Tools Panel:", "Double Column");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let app = Scope::App(crate::appearance::designcraft());
        assert_eq!(h.state().appearance.client().accepted().suite, accepted.suite, "for DesignCraft the suite is unchanged");
        assert_ne!(h.state().appearance.client().accepted().entry(&app), accepted.entry(&app), "OK writes DesignCraft's own choice");
        assert!(h.state().ui.tools_double_column);

        let mut h = open(with_preferences("interface"));
        steps(&mut h, 3);
        let suite = h.state().appearance.client().accepted().suite.clone();
        let at = h.query_all_by_label("All Apps").last().expect("Apply to › All Apps").rect().center();
        click_at(&mut h, at);
        pick_theme(&mut h, name);
        click(&mut h, Role::Button, "OK");
        assert_ne!(h.state().appearance.client().accepted().suite, suite, "with All Apps OK writes the suite's choice");
    }

    #[test]
    fn control_panel_dock_edits_draft_cancel_keeps_top_and_ok_saves_bottom() {
        let mut h = open(with_preferences("interface"));
        assert!(shows(&h, "Control Panel:"));
        assert_eq!(dialog(&h).s("controlBarDock"), "top");
        pick(&mut h, "Control Panel:", "Dock at Bottom");
        assert_eq!(dialog(&h).s("controlBarDock"), "bottom", "draft holds the change");
        assert_eq!(h.state().ui.control_bar_dock, crate::ControlBarDock::Top, "Cancel does not commit");
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().ui.control_bar_dock, crate::ControlBarDock::Top);

        let mut h = open(with_preferences("interface"));
        pick(&mut h, "Control Panel:", "Dock at Bottom");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().ui.control_bar_dock, crate::ControlBarDock::Bottom);
        crate::menus::activate(h.state_mut(), "app.preferences", &Value::Null);
        h.state_mut().ui.dialog.as_mut().expect("Preferences").fields.insert("section".into(), json!("interface"));
        steps(&mut h, 3);
        assert_eq!(dialog(&h).s("controlBarDock"), "bottom");
    }

    /// The framework successor of `preferences_first_setting_switches_interface_language`'s pick and Cancel, which
    /// keeps driving the native window.
    #[test]
    fn a_language_pick_applies_at_once_and_cancel_puts_back_the_one_it_opened_with() {
        let mut h = open(with_preferences("general"));
        pick(&mut h, "Interface Language", "Deutsch");
        assert_eq!(h.state().ui.language, "de", "a pick takes effect at once");
        assert_eq!(dialog(&h).id, "preferences", "the dialog stays open");
        assert!(shows(&h, crate::i18n::tr("de", "Interface Language")), "the form reads in German");
        click(&mut h, Role::Button, crate::i18n::tr("de", "Cancel").trim());
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().ui.language, "", "Cancel goes back to the language it opened with");
    }

    /// Issue #4117: with a document in Preview screen mode, Escape closes Preferences, and so does Cancel.
    #[test]
    fn escape_and_cancel_close_preferences_in_preview_screen_mode() {
        let preview = || {
            let mut app = with_preferences("general");
            app.run("view.screenMode", json!({"mode": "preview"})).unwrap();
            assert_eq!(app.ui.screen_mode, crate::ScreenMode::Preview);
            app
        };
        let mut h = open(preview());
        assert!(h.state().ui.dialog.is_some(), "Preferences is open");
        key(&mut h, Key::Escape);
        assert!(h.state().ui.dialog.is_none(), "Escape closes Preferences");
        let mut h = open(preview());
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none(), "Cancel closes Preferences");
    }

    #[test]
    fn units_and_a_typed_increment_set_the_documents_rulers_and_a_bad_default_increment_is_refused() {
        let mut h = open(with_preferences("units"));
        pick(&mut h, "Horizontal:", "Inches");
        pick(&mut h, "Vertical:", "Inches");
        type_into(&mut h, "Cursor Key:", "0.5 pt");
        assert_eq!(dialog(&h).s("keyboardIncrement"), "0.5 pt");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let st = &h.state().session.active().unwrap().doc.settings;
        assert_eq!((st.horizontal_units, st.vertical_units, st.keyboard_increment), (Unit::Inches, Unit::Inches, 0.5));

        // A document's settings skip a Cursor Key that isn't a measure; the defaults for new documents (no document
        // open) refuse it, as `preferences_with_no_document_set_the_units_of_new_documents` has it for the native window.
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = String::new();
        crate::menus::activate(&mut app, "app.preferences", &Value::Null);
        app.ui.dialog.as_mut().expect("Preferences").fields.insert("section".into(), json!("units"));
        let saved = app.session.prefs.default_units.keyboard_increment;
        let mut h = open(app);
        type_into(&mut h, "Cursor Key:", "wide");
        click(&mut h, Role::Button, "OK");
        assert_eq!(dialog(&h).id, "preferences", "text that isn't a measure keeps the dialog open");
        assert_eq!(h.state().session.prefs.default_units.keyboard_increment, saved, "the saved increment stays");
    }

    #[test]
    fn tab_moves_through_the_sections_controls() {
        let mut h = open(with_preferences("notes"));
        click(&mut h, Role::ListItem, "Notes");
        // Natural Tab reaches the section's option within the dialog's own stops (the list, the option, the footer).
        let stops = h.query_all_by(|n| matches!(n.role(), Role::ListItem | Role::CheckBox | Role::Button | Role::ComboBox)).count();
        let reached = (0..=stops).any(|_| {
            if h.get_by_role_and_label(Role::CheckBox, "Show Note Anchors in Layout View").is_focused() {
                return true;
            }
            key(&mut h, Key::Tab);
            false
        });
        assert!(reached, "Tab goes from the section list to the section's option");
        let before = dialog(&h).b("showNoteAnchors");
        key(&mut h, Key::Space);
        assert_eq!(dialog(&h).b("showNoteAnchors"), !before, "Space toggles it in the draft");
    }
}
