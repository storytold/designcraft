#[cfg(not(target_arch = "wasm32"))]
use super::render_worker;
use super::{Deserialize, Point, Serialize, SnapView, Unit, canvas, dialogs, page_history, panels, prefs, separations, story_editor, theme};

/// Context captured before any host file-picker or read await.
#[derive(Clone, Debug, Default)]
pub struct ImportRequest {
    pub purpose: String,
    pub target: Option<u64>,
    /// The objects selected when the file was asked for: a "place" replaces their graphic even
    /// if the selection changed while the file was being chosen (the web's file picker). `None`
    /// leaves the document's selection as it is.
    pub selection: Option<Vec<u64>>,
    /// File names wanted, lower case (Relink to Folder: the missing graphics' names), so the host
    /// reads only those from a chosen folder. Empty: any.
    pub wanted: Vec<String>,
    /// Which folder handed over the file ([`next_import_batch`]): files of a `folder:` purpose
    /// with the same batch are one folder. 0 for single files.
    pub batch: u64,
}

/// A new batch number for a folder handed over (see [`ImportRequest::batch`]), never 0.
pub fn next_import_batch() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub struct ImportedFile {
    pub request: ImportRequest,
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Closed panels, each with where it goes back, in the dock model's `Workspace::hidden` shape
/// (`[[panel, location], …]`). A floating panel's entry is where Dock Panel returns it.
/// Files from before this shape hold an object keyed by panel; it still loads.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct HiddenPanels(pub Vec<(String, craft_behavior::dock::Location<String>)>);

impl<'de> Deserialize<'de> for HiddenPanels {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Shape {
            List(Vec<(String, craft_behavior::dock::Location<String>)>),
            Keyed(std::collections::BTreeMap<String, craft_behavior::dock::Location<String>>),
        }
        let entries = match Shape::deserialize(deserializer)? {
            Shape::List(entries) => entries,
            Shape::Keyed(entries) => entries.into_iter().collect(),
        };
        let mut hidden = Self::default();
        for (panel, location) in entries {
            hidden.insert(panel, location);
        }
        Ok(hidden)
    }
}

impl HiddenPanels {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn contains_key(&self, panel: &str) -> bool {
        self.0.iter().any(|(p, _)| p == panel)
    }
    pub fn get(&self, panel: &str) -> Option<&craft_behavior::dock::Location<String>> {
        self.0.iter().find(|(p, _)| p == panel).map(|(_, location)| location)
    }
    /// Record where `panel` goes back, replacing an earlier entry.
    pub fn insert(&mut self, panel: String, location: craft_behavior::dock::Location<String>) {
        self.remove(&panel);
        self.0.push((panel, location));
    }
    pub fn remove(&mut self, panel: &str) {
        self.0.retain(|(p, _)| p != panel);
    }
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.iter().map(|(p, _)| p)
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScreenMode {
    #[default]
    Normal,
    Preview,
    Bleed,
    Slug,
    Presentation,
}

/// Which guides the canvas draws ([`UiState::shown_guides`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShownGuides {
    /// Ruler guides, margins and columns.
    pub rulers: bool,
    pub baseline_grid: bool,
}

/// The set of controls the Control panel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlBarMode {
    /// The Page tool's page controls.
    Page,
    /// The Character or Paragraph Formatting Controls.
    Text,
    /// The Table Formatting Controls (cells selected, or chosen in a table).
    Table,
    /// The object controls.
    Object,
}

impl ControlBarMode {
    /// The name `ui.inspect` reports.
    pub fn id(self) -> &'static str {
        match self {
            ControlBarMode::Page => "page",
            ControlBarMode::Text => "text",
            ControlBarMode::Table => "table",
            ControlBarMode::Object => "object",
        }
    }
}

/// The colour around the spread in Presentation: B, W and G pick it while presenting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresentationBackground {
    #[default]
    Black,
    White,
    Gray,
}

impl PresentationBackground {
    pub const ALL: [Self; 3] = [Self::Black, Self::White, Self::Gray];

    /// The name `view.presentationBackground` takes and returns.
    pub fn name(self) -> &'static str {
        match self {
            Self::Black => "black",
            Self::White => "white",
            Self::Gray => "gray",
        }
    }

    pub fn color(self) -> egui::Color32 {
        match self {
            Self::Black => egui::Color32::BLACK,
            Self::White => egui::Color32::WHITE,
            Self::Gray => egui::Color32::from_gray(128),
        }
    }
}

/// Where the Control panel docks in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ControlBarDock {
    #[default]
    Top,
    Bottom,
}

impl ControlBarDock {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }

    pub const fn toggled(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }
}

/// Pages selected in the Pages panel for one document (session-only; never carries over to
/// another document).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PagesSelection {
    pub uid: u64,
    pub identity_epoch: u64,
    pub removal_seq: u64,
    pub checked_revision: u64,
    pub pages: Vec<designcraft_doc::PageId>,
    pub anchor: Option<designcraft_doc::PageId>,
}

/// A saved workspace: which bars show and where the panels are.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedWorkspace {
    pub name: String,
    pub control_bar: bool,
    pub control_bar_dock: ControlBarDock,
    pub task_bar: bool,
    pub task_bar_pin: Option<[f32; 2]>,
    pub tools_double_column: bool,
    pub dock_tab: String,
    pub dock_expanded: bool,
    pub open_panel: Option<String>,
    pub floating: Vec<(String, [f32; 2])>,
    /// Custom panel membership and placement; absent in older workspace files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docking: Option<craft_behavior::dock::Layout<String>>,
    #[serde(default, skip_serializing_if = "HiddenPanels::is_empty")]
    pub docking_hidden: HiddenPanels,
    /// The workspace's own iconic column (see [`UiState::icon_groups`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_groups: Option<Vec<Vec<String>>>,
    /// The icon rail beside the Properties column (see [`UiState::rail`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rail: Option<Vec<Vec<String>>>,
    /// Saved with New Workspace › Capture › Panel Locations off: choosing the workspace leaves the
    /// bars and panels where they are.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_panels: bool,
    /// New Workspace › Capture › Menu Customization: the menu items hidden with Edit › Menus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_menu_items: Option<Vec<String>>,
}

impl SavedWorkspace {
    /// The bars and panels `ui` shows, as workspace `name`.
    pub fn capture(ui: &UiState, name: &str) -> Self {
        Self {
            name: name.to_string(),
            control_bar: ui.control_bar,
            control_bar_dock: ui.control_bar_dock,
            task_bar: ui.task_bar,
            task_bar_pin: ui.task_bar_pin,
            tools_double_column: ui.tools_double_column,
            dock_tab: ui.dock_tab.clone(),
            dock_expanded: ui.dock_expanded,
            open_panel: ui.open_panel.clone(),
            floating: ui.floating.clone(),
            docking: ui.docking.clone(),
            docking_hidden: ui.docking_hidden.clone(),
            icon_groups: ui.icon_groups.clone(),
            rail: ui.rail.clone(),
            keep_panels: false,
            hidden_menu_items: None,
        }
    }

    /// Show the bars and panels this workspace holds.
    pub fn apply_panels(self, ui: &mut UiState) {
        ui.control_bar = self.control_bar;
        ui.control_bar_dock = self.control_bar_dock;
        ui.task_bar = self.task_bar;
        ui.task_bar_pin = self.task_bar_pin;
        ui.tools_double_column = self.tools_double_column;
        ui.dock_tab = self.dock_tab;
        ui.dock_expanded = self.dock_expanded;
        ui.open_panel = self.open_panel;
        ui.floating = self.floating;
        ui.docking = self.docking;
        ui.docking_hidden = self.docking_hidden;
        ui.icon_groups = self.icon_groups;
        ui.rail = self.rail;
    }
}

/// The generation of the built-in workspaces' panels (`menus::workspace_groups`, the Essentials
/// tab group). A built-in workspace's arrangement saved with an earlier one shows panels the
/// workspace no longer has, so reading it resets the workspace (`prefs`).
pub const WORKSPACES_VERSION: u32 = 1;

/// A missing on-by-default bool stays on. `bool::default` is false.
fn default_true() -> bool {
    true
}

/// A missing snap zone stays at the factory width, in screen pixels.
fn default_zone() -> f64 {
    4.0
}

/// File › Export PDF… options: the values persisted in `UiState.pdf_export` and used as the
/// dialog's defaults. Serialised as `pdfExport` with camelCase field names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PdfExportSettings {
    /// Preset (one of the five presets, or "Custom" after a manual edit).
    pub preset: String,
    /// PDF standard (`none`, `x1a`, `x4`, `a2b`).
    pub standard: String,
    /// `file.exportPdf`'s legacy `compressImages` (JPEG quality 90): the dialog's Compression per
    /// image class replaces it, so the dialog clears it (settings that had it on now get the
    /// classes: JPEG at quality high for colour and grey).
    pub compress_images: bool,
    /// Compression › Color Images: Downsampling (`none`, `average`, `subsample`, `bicubic`) to
    /// `color_ppi` for images above `color_above`; Compression `auto`, `jpeg` or `zip`; Image
    /// Quality `maximum`, `high`, `medium`, `low` or `minimum` (for JPEG).
    pub color_downsample: String,
    pub color_ppi: String,
    pub color_above: String,
    pub color_compression: String,
    pub color_quality: String,
    /// Compression › Grayscale Images.
    pub gray_downsample: String,
    pub gray_ppi: String,
    pub gray_above: String,
    pub gray_compression: String,
    pub gray_quality: String,
    /// Compression › Monochrome Images (always ZIP).
    pub mono_downsample: String,
    pub mono_ppi: String,
    pub mono_above: String,
    /// Output › Color Conversion: `none`, `destination` or `preserveNumbers`.
    pub color_conversion: String,
    /// Output › Destination: a CMYK profile name or sRGB's; empty = the working CMYK.
    pub destination: String,
    /// Transparency flattener preset (`""` = none, `high`, `medium`, `low`).
    pub flatten: String,
    /// Whether `flatten` was explicitly chosen (so `""` keeps live transparency rather than
    /// falling back to `UiState.flattener`, while older builds still read `flatten = ""` cleanly).
    #[serde(default)]
    pub flatten_chosen: bool,
    pub spreads: bool,
    /// Marks and Bleeds › Use Document Bleed Settings; off, the export takes `bleed_top`… as its
    /// own bleed.
    pub bleed: bool,
    /// The export's own bleed (top, bottom, inside, outside) with its unit, as the dialog last
    /// used it; empty for none.
    pub bleed_top: String,
    pub bleed_bottom: String,
    pub bleed_inside: String,
    pub bleed_outside: String,
    /// Marks and Bleeds › Include Slug Area.
    pub slug: bool,
    /// The export's own slug area with its unit; empty for the document's.
    pub slug_top: String,
    pub slug_bottom: String,
    pub slug_inside: String,
    pub slug_outside: String,
    pub marks_crop: bool,
    pub marks_bleed: bool,
    pub marks_registration: bool,
    pub marks_color_bars: bool,
    pub marks_page_info: bool,
    /// `default` or `japanese`.
    pub marks_type: String,
    /// The weight and the offset with their unit; a bare number is in points.
    pub marks_weight: String,
    pub marks_offset: String,
    /// File › Export PDF › Advanced › Tagged PDF.
    pub tagged: bool,
}

impl Default for PdfExportSettings {
    fn default() -> Self {
        PdfExportSettings {
            preset: "Desktop Printing".into(),
            standard: "none".into(),
            compress_images: false,
            // As the Desktop Printing preset: colour and grey to 300 ppi above 450, automatic
            // compression at maximum quality, monochrome to 1200 ppi above 1800.
            color_downsample: "bicubic".into(),
            color_ppi: "300".into(),
            color_above: "450".into(),
            color_compression: "auto".into(),
            color_quality: "maximum".into(),
            gray_downsample: "bicubic".into(),
            gray_ppi: "300".into(),
            gray_above: "450".into(),
            gray_compression: "auto".into(),
            gray_quality: "maximum".into(),
            mono_downsample: "bicubic".into(),
            mono_ppi: "1200".into(),
            mono_above: "1800".into(),
            color_conversion: "none".into(),
            destination: String::new(),
            flatten: "".into(),
            flatten_chosen: false,
            spreads: false,
            bleed: true,
            bleed_top: String::new(),
            bleed_bottom: String::new(),
            bleed_inside: String::new(),
            bleed_outside: String::new(),
            slug: false,
            slug_top: String::new(),
            slug_bottom: String::new(),
            slug_inside: String::new(),
            slug_outside: String::new(),
            marks_crop: false,
            marks_bleed: false,
            marks_registration: false,
            marks_color_bars: false,
            marks_page_info: false,
            marks_type: "default".into(),
            marks_weight: "0.25 pt".into(),
            marks_offset: "6 pt".into(),
            tagged: true,
        }
    }
}

impl PdfExportSettings {
    /// Whether the Export PDF dialog has not overridden the global flattener preset
    /// (`UiState.flattener`).
    pub fn uses_global_flatten(&self) -> bool {
        !self.flatten_chosen && self.flatten.is_empty()
    }

    /// The flattener preset to seed the Export PDF dialog, Separations Preview, and the
    /// `Edit › Transparency Flattener Presets` menu checkmark with (`""` = live transparency,
    /// `"high"`, `"medium"`, or `"low"`). An unchosen empty value (`""` with
    /// `flatten_chosen == false`) falls back to `global` (`UiState.flattener`); once explicitly
    /// chosen (or non-empty), the saved `flatten` value is kept.
    pub fn resolved_flatten<'a>(&'a self, global: &'a str) -> &'a str {
        if self.uses_global_flatten() { global } else { &self.flatten }
    }
}

/// The viewport of New Window's OS window, which shows pane 1.
pub(crate) fn second_window_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("designcraft_second_window")
}

/// Which Properties sections show their `•••` extras, kept between sessions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PropertiesMore {
    pub transform: bool,
    pub text_wrap: bool,
    pub frame_fitting: bool,
    pub character: bool,
    pub paragraph: bool,
}

/// What Flattener Preview highlights on the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlattenerHighlight {
    #[default]
    None,
    /// Every object that involves transparency.
    Transparent,
    /// The objects export draws into the flattener's images.
    Affected,
    /// The areas export rasterises.
    Rasterized,
}

impl FlattenerHighlight {
    /// Each highlight with its parameter value and English name.
    pub const ALL: [(Self, &'static str, &'static str); 4] = [
        (Self::None, "none", "None"),
        (Self::Transparent, "transparent", "Transparent Objects"),
        (Self::Affected, "affected", "Affected Objects"),
        (Self::Rasterized, "rasterized", "Rasterized Areas"),
    ];

    pub fn key(self) -> &'static str {
        Self::ALL.iter().find(|h| h.0 == self).map_or("none", |h| h.1)
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.iter().find(|h| h.1 == key).map(|h| h.0)
    }
}

/// Persisted UI state.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UiState {
    /// The old interface level nearest to what shows: earlier versions read it, the level swatches and menu checks
    /// show it. [`Self::theme`] is the choice.
    pub brightness: theme::Brightness,
    /// The theme choice DesignCraft keeps (`themeLight`, `themeDark`, `appearanceMode`, `contrast`, `motion`, …).
    #[serde(flatten)]
    pub theme: crate::appearance::ThemeRecord,
    pub screen_mode: ScreenMode,
    /// The screen mode leaving Presentation returns to: the one it was entered from.
    pub presentation_return: ScreenMode,
    /// The view (by its `views` key) Presentation was entered from; leaving puts it back.
    #[serde(skip)]
    pub presentation_view: Option<(u64, View)>,
    /// The page in that view and the place on it, for Go Back after leaving Presentation.
    #[serde(skip)]
    pub presentation_page: Option<(designcraft_doc::ids::PageId, designcraft_geom::Vec2)>,
    /// That view's Go Back / Go Forward history; leaving puts it back with one jump added.
    #[serde(skip)]
    pub(crate) presentation_history: Option<page_history::PageHistory>,
    /// The text and cell selection before a menu command or a key forwarded from a floating panel
    /// changed it; the canvas announces the change on its next frame.
    #[serde(skip)]
    pub(crate) table_announce_from: Option<crate::canvas::TableSelection>,
    /// A status line message said aloud on the next frame through the polite live region: one
    /// that comes away from the keyboard focus, such as a refused or partial paste or a table note
    /// on the canvas.
    #[serde(skip)]
    pub(crate) status_announce: Option<String>,
    /// Presentation's background, kept for the session only.
    #[serde(skip)]
    pub presentation_background: PresentationBackground,
    pub frame_edges: bool,
    pub rulers: bool,
    pub guides: bool,
    pub baseline_grid: bool,
    pub document_grid: bool,
    pub text_threads: bool,
    /// View › Extras › Show Link Badge: the chain on frames showing a linked file.
    pub link_badge: bool,
    pub hidden_characters: bool,
    /// View › Structure › Show Tagged Frames.
    pub tagged_frames: bool,
    /// Edit › Menus: hidden menu items (`menu/label`), and Show Full Menus.
    pub hidden_menu_items: Vec<String>,
    pub show_full_menus: bool,
    /// Scripts panel: saved scripts (name, text).
    pub scripts: Vec<(String, String)>,
    /// View › Structure › Show Tag Markers.
    pub tag_markers: bool,
    /// Flattener Preview (View menu and Window › Output): what the canvas highlights.
    #[serde(skip)]
    pub flattener_highlight: FlattenerHighlight,
    /// Flattener Preview: the flattener preset the highlight follows ("high", "medium" or "low");
    /// empty, the one PDF export uses, else Medium Resolution.
    #[serde(skip)]
    pub flattener_preset: String,
    /// Tab / Shift+Tab: 1 = every panel hidden, 2 = all but the Tools panel (0 = shown).
    /// Session-only so panels never stay hidden across restarts.
    #[serde(skip)]
    pub hidden_panels: u8,
    /// "Don't show again" in the warning before deleting pages that contain objects.
    pub skip_delete_pages_warning: bool,
    /// The printer the Print dialog last sent a job to; empty for none yet, or the system's default queue.
    pub print_printer: String,
    /// The section of the Print dialog shown last, by its id; empty for the first.
    pub print_section: String,
    /// The Pages panel's parents part as its divider was last dragged, and the height the two
    /// parts shared then (None: a few rows).
    pub pages_parents_height: Option<[f32; 2]>,
    /// The parent selected (clicked) in the Pages panel's parents list: what the panel menu's
    /// Duplicate Parent Spread, Parent Options and Delete Parent act on, with the uid of the
    /// document it belongs to (a selection never carries over to another document or session).
    #[serde(skip)]
    pub pages_selected_parent: Option<(u64, designcraft_doc::SpreadId)>,
    /// The document (its uid) whose parents were being edited when it was last active, to notice that they are left.
    #[serde(skip)]
    pub pages_parents_edited: Option<u64>,
    /// Pages selected in the Pages panel for one document (session-only; never carries over to
    /// another document or session).
    #[serde(skip)]
    pub pages_selection: Option<PagesSelection>,
    /// The part of the Pages panel whose menu's Select by Name was picked, until the panel's next pass arms it.
    #[serde(skip)]
    pub(crate) pages_select_by_name: Option<panels::pages::NamedList>,
    /// The rows selected in the list panels (styles, swatches, layers), per document (session-only).
    #[serde(skip)]
    pub lists: crate::list_select::ListSelections,
    /// The Preflight panel's closed categories, selected issue and page range (session-only).
    #[serde(skip)]
    pub(crate) preflight_list: crate::panels::preflight::PanelState,
    /// Which style groups the style panels show open, by kind and group path; a group not here is open (session-only).
    #[serde(skip)]
    pub style_groups_open: std::collections::HashMap<(designcraft_doc::StyleKind, String), bool>,
    /// The style each style panel showed as current on its last pass, by kind and document identity: when the current
    /// style changes, the groups holding it open (session-only).
    #[serde(skip)]
    pub style_current_shown: std::collections::HashMap<(designcraft_doc::StyleKind, (u64, u64)), Option<String>>,
    /// A change the style dialogs made away from the panel's focus (a load's result, a deleted group), for the next pass
    /// of the window to announce through the polite live region.
    #[serde(skip)]
    pub style_announcement: Option<String>,
    /// The Pages panel's Panel Options.
    pub pages_panel: panels::pages::PanelOptions,
    /// The Special Characters panel shows a grid of cells, not a list with a description per row.
    pub special_characters_grid: bool,
    /// The Paragraph panel menu for the selection: the rows its group's menu lists and their states on the framework's
    /// board. Read at the start of each frame when the dock asked for the rows in the last frame that drew the window,
    /// else `None`; when the dock asks for them in a frame that began with `None`, they are read in the pass, and their
    /// states reach the board the frame after.
    #[serde(skip)]
    pub paragraph_menu: Option<Vec<Vec<crate::panels::properties::paragraph_menu::MenuEntry>>>,
    /// The dock asked for the Paragraph panel's menu rows in the last frame that drew the window (cleared as a frame's
    /// first pass starts).
    #[serde(skip)]
    pub paragraph_menu_asked: bool,
    /// The Trap Presets panel shows the names alone, in lower rows.
    pub trap_presets_small_rows: bool,
    /// The trap preset the panel scrolls to in its next pass.
    #[serde(skip)]
    pub trap_presets_reveal: Option<String>,
    /// The Trap Presets panel menu with its states for the framework's board, read as `paragraph_menu` is.
    #[serde(skip)]
    pub trap_presets_menu: Option<Vec<Vec<panels::trap_presets::MenuEntry>>>,
    /// The dock asked for the Trap Presets panel's menu rows in the last frame that drew the window.
    #[serde(skip)]
    pub trap_presets_menu_asked: bool,
    /// The file Load Trap Presets reads once its question about taken names is answered: `trap.presetLoad`'s parameters.
    #[serde(skip)]
    pub trap_load: Option<std::sync::Arc<serde_json::Value>>,
    /// Edit › Color Settings (re-applied at start).
    pub color_settings: Option<designcraft_color::cms::ColorSettings>,
    /// ICC files loaded with Edit › Color Settings › Load Profile… (loaded again at start, before
    /// `color_settings`, so a loaded working space stays chosen).
    pub color_profiles: Vec<String>,
    /// The folder of the last file or folder picked for a relink (Relink…, Relink to Folder…,
    /// Locate, Relink File Extension): where the pickers start with Default Relink Folder set to
    /// Most Recent Folder.
    pub last_relink_folder: Option<String>,
    /// Links panel › Search for Missing Links in the Chosen Folder: Relink… also relinks the other
    /// missing graphics found from the chosen file, and Relink to Folder… relinks only missing ones.
    pub relink_search_folder: bool,
    /// View › Proof Colors and View › Proof Setup.
    pub proof_colors: bool,
    pub proof_setup: designcraft_color::cms::ProofSetup,
    /// Edit › Spelling › Dynamic Spelling: misspelled words underlined on the canvas.
    pub dynamic_spelling: bool,
    /// Preferences › Story Editor Display: text size (points).
    pub story_editor_size: f32,
    /// View › Story Editor › Show/Hide Depth Ruler.
    pub story_editor_depth_ruler: bool,
    /// View › Story Editor › Show/Hide Style Name Column.
    pub story_editor_style_column: bool,
    /// Width of the Story Editor's style name column, in screen points (set by dragging its bar or by
    /// `view.storyEditorStyleColumn` `width`).
    pub story_editor_style_width: f32,
    /// View › Story Editor › Show/Hide Paragraph Break Marks.
    pub story_editor_paragraph_marks: bool,
    /// The Color Picker's component (its radio button, as `PickComp::key`: `h`, `s`, `b`, `l`,
    /// `la`, `lb`, `r`, `g`, `bl`), kept between openings and sessions, as Photoshop's picker is.
    pub color_picker_component: String,
    /// The Color panel shows the colour wheel under its channels instead of the spectrum.
    pub color_panel_wheel: bool,
    /// Preferences › General › Interface Language: built-in codes are listed in `i18n::LANGUAGES`,
    /// and optional `craft-i18n`-backed codes (such as `"tr"`) are accepted when their catalog is
    /// embedded (`i18n::is_supported_language`).
    pub language: String,
    /// Edit › Transparency Flattener Presets: "" (none), "high", "medium" or "low" for PDF export.
    pub flattener: String,
    /// File › Export PDF… options (persisted; see `PdfExportSettings`).
    pub pdf_export: PdfExportSettings,
    /// File › Export Layouts and Versions…: the last job exported (persisted).
    pub export_batch: Option<designcraft_engine::cmd::export_batch::ExportJob>,
    /// The Preview checkbox of Paragraph/Character Style Options, remembered between openings.
    pub style_preview: bool,
    /// View › Separations Preview: the plate shown and the ink limit; `None` is off.
    #[serde(skip)]
    pub separations: Option<separations::Separations>,
    /// The percentages the preview's Ink Limit and Rich Black were last used at.
    #[serde(skip)]
    pub separations_kept: separations::Kept,
    /// Separations Preview: a plate shown alone is a black film; off, it shows in its ink's color.
    pub separations_single_black: bool,
    /// View › Display Performance.
    pub display_quality: designcraft_render::DisplayQuality,
    /// Preferences › Interface › UI scaling (1 = 100%).
    pub ui_scale: f32,
    /// Preferences › Appearance of Black: 100% K on screen as rich black (InDesign's default,
    /// Display All Blacks as Rich Black; off: accurately, as dark grey).
    pub rich_black: bool,
    /// View › Overprint Preview.
    pub overprint_preview: bool,
    /// Edit › Keyboard Shortcuts: the active shortcut set's changes to the default shortcuts, which
    /// the keymap uses. Saved as `shortcuts` and `shortcutsMore` (see `prefs::saved_shortcuts`),
    /// which earlier versions read.
    #[serde(flatten, with = "prefs::saved_shortcuts")]
    pub shortcuts: craft_keymap::Overrides,
    /// The user's named shortcut sets and which one is active (see `shortcuts_dialog`).
    #[serde(deserialize_with = "prefs::lenient_sets")]
    pub shortcut_sets: craft_keymap::Profiles,
    pub control_bar: bool,
    pub control_bar_dock: ControlBarDock,
    /// Whether the text Control panel shows Paragraph Formatting Controls (¶) rather than Character Formatting Controls (A).
    pub control_bar_para_mode: bool,
    /// Set by Control Panel Focus: the Control panel moves keyboard focus to its first focusable control on its next pass.
    #[serde(skip)]
    pub control_bar_focus_pending: bool,
    /// The mode the user chose with the mode strip for one table: ((document uid, epoch), story, table) and true for
    /// the Table Formatting Controls, false for the text controls. Session state; cleared when the selection leaves
    /// that table.
    #[serde(skip)]
    pub control_bar_table_choice: Option<(((u64, u64), designcraft_doc::StoryId, u64), bool)>,
    /// The mode the Control panel showed on its last pass, so a change made by the selection is announced once.
    #[serde(skip)]
    pub control_bar_last_mode: Option<ControlBarMode>,
    /// Set by `window.controlBarMode`: the next mode change came from the user's choice and is not announced.
    #[serde(skip)]
    pub control_bar_mode_chosen: bool,
    pub tools_double_column: bool,
    /// The front tab of the default layout's Properties · Pages · Layers · Links group. `dock_tab`,
    /// `open_panel`, `floating`, `dock_expanded`, `icon_groups` and `rail` describe a workspace's
    /// default layout (`panel_docking::default_layout`).
    pub dock_tab: String,
    /// The panel it opens below that group (no built-in workspace opens one).
    pub open_panel: Option<String>,
    /// Its floating panels, and the float-only panels' windows (Type › Tabs): (panel id,
    /// top-left position). A customized layout holds its own floating panels.
    pub floating: Vec<(String, [f32; 2])>,
    /// The panel layout once the user customizes it; `None` is the workspace's default layout
    /// (`panel_docking::default_layout`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docking: Option<craft_behavior::dock::Layout<String>>,
    #[serde(default, skip_serializing_if = "HiddenPanels::is_empty")]
    pub docking_hidden: HiddenPanels,
    /// The panel (or the canvas) last clicked or selected in the docking layout, while the panel
    /// stays where the user left it.
    #[serde(skip)]
    pub docking_focused: Option<String>,
    /// Invalidates in-flight gestures when a workspace is replaced.
    #[serde(skip)]
    pub docking_generation: u64,
    /// One-frame reveal request; z-order is never persisted.
    #[serde(skip)]
    pub docking_raise: Option<String>,
    /// The panel last revealed explicitly, which `ui.set closePanel` closes.
    #[serde(skip)]
    pub docking_opened: Option<String>,
    /// The panel whose iconic-column flyout is open, as of the last frame or a command that
    /// opened it.
    #[serde(skip)]
    pub docking_flyout: Option<String>,
    /// Auto-Collapse Iconic Panels: a flyout closes on Escape or a click outside it. Off by
    /// default. Saved as `autoCollapseIconicPanels`: `dockAutoCollapse` in older preference files
    /// holds a default of on, so it is not read.
    #[serde(rename = "autoCollapseIconicPanels")]
    pub dock_auto_collapse: bool,
    /// Whether the default layout's outer column is expanded (false: collapsed to icons).
    pub dock_expanded: bool,
    /// A workspace's iconic panel groups (`menus::workspace_groups`), shown with their names in the
    /// iconic column, with no Properties column; `None` is the Properties column beside the icon
    /// rail of `rail`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_groups: Option<Vec<Vec<String>>>,
    /// The language the panels' names were measured in and each panel's name width in it, as the dock sets the names
    /// beside their icons (`panel_docking::measure_names`): a column of named groups is as wide as its longest name.
    /// Empty until the window has measured them.
    #[serde(skip)]
    pub(crate) icon_names: (String, Vec<(String, f32)>),
    /// The icon rail beside the Properties column, top to bottom, as a custom workspace saved it;
    /// `None` is no rail, as in Essentials.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rail: Option<Vec<Vec<String>>>,
    pub units: Unit,
    pub workspace: String,
    /// The generation of the built-in workspaces the saved panel arrangements were made with
    /// ([`WORKSPACES_VERSION`]); files without it are older (0).
    #[serde(default)]
    pub workspaces_version: u32,
    /// Window › Workspace › New Workspace: saved panel arrangements.
    pub custom_workspaces: Vec<SavedWorkspace>,
    /// The user's panel arrangement of each workspace left since its last reset, by workspace
    /// name: choosing the workspace again brings it back, and Reset forgets it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workspace_layouts: Vec<SavedWorkspace>,
    /// File › New › Document › Recent: the settings of the last documents made, newest first.
    pub recent_new_documents: Vec<designcraft_doc::build::NewDocument>,
    /// The kinds of item Quick Apply leaves out (`QuickType::key`); a kind a later version adds is listed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quick_apply_hidden: Vec<String>,
    /// The commands last picked in Quick Apply, newest first, by id (a style's names the style).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quick_apply_recent: Vec<String>,
    /// The folder of the last file saved or exported: where the save dialog starts for a
    /// document never saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_save_folder: Option<String>,
    /// The font menus' sample text (a key of `panels::FONT_SAMPLES`) and size (0–2).
    pub font_sample: String,
    pub font_preview_size: u8,
    /// File › New › Document › Preview, kept for the session.
    #[serde(skip)]
    pub new_document_preview: bool,
    /// Transform reference point (0..8, row-major; 0 = top-left).
    pub ref_point: u8,
    /// Align To target (`selection`, `keyObject`, `margins`, `page`, `spread`).
    pub align_to: String,
    /// Align › Distribute Spacing › Use Spacing: the gap between objects is `spacing`.
    pub use_spacing: bool,
    /// Distribute Spacing › Use Spacing's value, in points.
    pub spacing: f64,
    /// Align › Distribute Objects › Use Spacing: the chosen edges or centres are `object_spacing` apart.
    pub use_object_spacing: bool,
    /// Distribute Objects › Use Spacing's value, in points.
    pub object_spacing: f64,
    /// Properties > Text Style tab: 0 = Paragraph Styles, 1 = Character Styles.
    pub text_style_tab: u8,
    /// Properties: the sections whose `•••` extras are shown.
    pub properties_more: PropertiesMore,
    /// View › Grids & Guides › Lock Guides: ruler guides can't be dragged.
    pub guides_locked: bool,
    pub smart_guides: bool,
    #[serde(default = "default_true")]
    pub snap_to_guides: bool,
    pub snap_to_document_grid: bool,
    #[serde(default = "default_true")]
    pub align_edges: bool,
    #[serde(default = "default_true")]
    pub align_centers: bool,
    #[serde(default = "default_true")]
    pub smart_dimensions: bool,
    #[serde(default = "default_true")]
    pub smart_spacing: bool,
    #[serde(default = "default_zone")]
    pub snap_zone: f64,
    /// Tools panel: Formatting Affects Text (J): with text frames selected, colour edits go to
    /// their text instead of the frames.
    pub formatting_affects_text: bool,
    /// Window > Contextual Task Bar.
    pub task_bar: bool,
    /// Where the Contextual Task Bar is pinned: its top-left, in points from the canvas's top-left
    /// (`None`: it follows the selection).
    pub task_bar_pin: Option<[f32; 2]>,
    /// Where the Contextual Task Bar was last shown, like [`Self::task_bar_pin`].
    #[serde(skip)]
    pub task_bar_at: Option<[f32; 2]>,
    /// Help › About DesignCraft is open.
    pub about: bool,
    /// The About window's tab: 0 About, 1 Contributors, 2 Models (`about::ABOUT_TABS`).
    #[serde(skip)]
    pub about_tab: u8,
    /// URLs to open in the browser on the next frame (Help links, About, start screen).
    pub pending_urls: Vec<String>,
    #[serde(skip)]
    pub status: String,
    /// The status bar already drew, this session, that the history budget released older Undo
    /// steps; it says so once and never again.
    #[serde(skip)]
    pub history_trim_told: bool,
    /// The budget released steps and the notice has not been drawn yet: it waits for a status bar
    /// it may use, and is written again if its line was replaced before the bar drew it.
    #[serde(skip)]
    pub history_trim_pending: bool,
    /// The status line as the last poll saw it, and when it was first seen (`now_ms`): how long
    /// the line has been up, which says whether the trim notice may take its place.
    #[serde(skip)]
    pub status_noted: String,
    #[serde(skip)]
    pub status_since_ms: f64,
    /// Repaint requests the blocked notice made, and the earliest time they asked for (`now_ms`),
    /// for tests.
    #[cfg(test)]
    #[serde(skip)]
    pub history_wake_requests: usize,
    #[cfg(test)]
    #[serde(skip)]
    pub history_wake_at_ms: Option<f64>,
    #[serde(skip)]
    pub dialog: Option<dialogs::Dialog>,
    /// Table › Create Table's armed table cursor: the next drag on the canvas draws the table's frame.
    #[serde(skip)]
    pub table_cursor: Option<crate::canvas::table_cursor::TableCursor>,
    #[serde(skip)]
    pub palette: Option<String>,
    #[serde(skip)]
    pub flyout: Option<usize>,
    /// Type › Tabs: the selected stop and where the panel sits.
    #[serde(skip)]
    pub tabs_panel: panels::tabs::PanelState,
    /// The colour and gradient swatches applied last: what Apply Color (,) and Apply Gradient (.)
    /// apply again.
    #[serde(skip)]
    pub last_color: Option<String>,
    #[serde(skip)]
    pub last_gradient: Option<String>,
    /// Fill/Stroke proxy (Tools and Color panels): the stroke is in front, so Apply None and the
    /// Color panel act on it (X toggles).
    #[serde(skip)]
    pub stroke_front: bool,
    /// The Effects panel's current level, its primary one: what its Blending, Opacity and shadow fields, the fx menu
    /// and the Effects dialog edit. Session-only: a reopened document starts at Object.
    #[serde(skip)]
    pub effects_level: designcraft_doc::Level,
    /// The Effects panel's selected levels, the current one among them: what Remove Effects clears. Session-only.
    #[serde(skip)]
    pub effects_levels: Vec<designcraft_doc::Level>,
    /// The fixed end of a Shift range in the Effects panel's level list.
    #[serde(skip)]
    pub(crate) effects_levels_anchor: Option<designcraft_doc::Level>,
    /// Whether the selection the current level last followed was a text selection and a content selection, so the
    /// start of either is told from its continuation (`follow_effects_level`).
    #[serde(skip)]
    pub(crate) effects_level_seen: (bool, bool),
    /// The document (its `identity_epoch`) the Effects level state belongs to: another document, or the same one
    /// closed and reopened, starts again at Object.
    #[serde(skip)]
    pub(crate) effects_level_doc: Option<u64>,
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            brightness: theme::Brightness::MediumDark,
            theme: Default::default(),
            screen_mode: ScreenMode::Normal,
            presentation_return: ScreenMode::Normal,
            presentation_view: None,
            presentation_page: None,
            presentation_history: None,
            table_announce_from: None,
            status_announce: None,
            presentation_background: PresentationBackground::Black,
            frame_edges: true,
            rulers: true,
            guides: true,
            baseline_grid: false,
            document_grid: false,
            text_threads: false,
            link_badge: true,
            hidden_characters: false,
            tagged_frames: false,
            hidden_menu_items: Vec::new(),
            show_full_menus: false,
            story_editor_size: 14.0,
            story_editor_depth_ruler: true,
            story_editor_style_column: true,
            story_editor_style_width: story_editor::STYLE_COLUMN_WIDTH,
            story_editor_paragraph_marks: false,
            color_picker_component: "r".into(),
            color_panel_wheel: false,
            scripts: vec![
                ("Number the pages".into(), "# A page-number frame at the bottom of the current page.\nframe.create {\"rect\": [288, 740, 324, 760], \"content\": \"text\", \"text\": \"\"}\ntext.select {\"story\": \"$0.story\", \"anchor\": 0, \"focus\": 0}\ntext.insert {\"text\": \"\\ue000\", \"raw\": true}".into()),
                ("Two-column grid".into(), "# Four text frames in a 2 × 2 grid.\nframe.grid {\"rect\": [36, 36, 576, 756], \"cols\": 2, \"rows\": 2, \"gutter\": 12}".into()),
            ],
            tag_markers: false,
            flattener_highlight: FlattenerHighlight::None,
            flattener_preset: String::new(),
            hidden_panels: 0,
            skip_delete_pages_warning: false,
            print_printer: String::new(),
            print_section: String::new(),
            pages_parents_height: None,
            pages_selected_parent: None,
            pages_parents_edited: None,
            pages_selection: None,
            pages_select_by_name: None,
            lists: Default::default(),
            preflight_list: Default::default(),
            style_groups_open: Default::default(),
            style_current_shown: Default::default(),
            style_announcement: None,
            pages_panel: Default::default(),
            special_characters_grid: false,
            paragraph_menu: None,
            paragraph_menu_asked: false,
            trap_presets_small_rows: false,
            trap_presets_reveal: None,
            trap_presets_menu: None,
            trap_presets_menu_asked: false,
            trap_load: None,
            color_settings: None,
            color_profiles: Vec::new(),
            last_relink_folder: None,
            relink_search_folder: true,
            proof_colors: false,
            proof_setup: Default::default(),
            dynamic_spelling: false,
            language: String::new(),
            flattener: String::new(),
            pdf_export: PdfExportSettings::default(),
            export_batch: None,
            style_preview: false,
            separations: None,
            separations_kept: Default::default(),
            separations_single_black: true,
            display_quality: designcraft_render::DisplayQuality::High,
            ui_scale: 1.0,
            rich_black: true,
            overprint_preview: false,
            shortcuts: Default::default(),
            shortcut_sets: Default::default(),
            control_bar: false,
            control_bar_dock: ControlBarDock::Top,
            control_bar_para_mode: false,
            control_bar_focus_pending: false,
            control_bar_table_choice: None,
            control_bar_last_mode: None,
            control_bar_mode_chosen: false,
            tools_double_column: false,
            dock_tab: "properties".into(),
            open_panel: None,
            floating: Vec::new(),
            docking: None,
            docking_hidden: Default::default(),
            docking_generation: 0,
            docking_raise: None,
            icon_names: Default::default(),
            docking_opened: None,
            docking_flyout: None,
            dock_auto_collapse: false,
            docking_focused: None,
            dock_expanded: true,
            icon_groups: None,
            rail: None,
            units: Unit::Picas,
            workspace: "Essentials".into(),
            workspaces_version: WORKSPACES_VERSION,
            custom_workspaces: Vec::new(),
            workspace_layouts: Vec::new(),
            recent_new_documents: Vec::new(),
            quick_apply_hidden: Vec::new(),
            quick_apply_recent: Vec::new(),
            last_save_folder: None,
            font_sample: "selected".into(),
            font_preview_size: 1,
            new_document_preview: false,
            ref_point: 0,
            align_to: "selection".into(),
            use_spacing: false,
            spacing: 0.0,
            use_object_spacing: false,
            object_spacing: 0.0,
            text_style_tab: 0,
            properties_more: PropertiesMore::default(),
            guides_locked: false,
            smart_guides: true,
            snap_to_guides: true,
            snap_to_document_grid: false,
            align_edges: true,
            align_centers: true,
            smart_dimensions: true,
            smart_spacing: true,
            snap_zone: 4.0,
            formatting_affects_text: false,
            task_bar: true,
            task_bar_pin: None,
            task_bar_at: None,
            about: false,
            about_tab: 0,
            pending_urls: Vec::new(),
            status: String::new(),
            history_trim_told: false,
            history_trim_pending: false,
            status_noted: String::new(),
            status_since_ms: 0.0,
            #[cfg(test)]
            history_wake_requests: 0,
            #[cfg(test)]
            history_wake_at_ms: None,
            dialog: None,
            table_cursor: None,
            palette: None,
            flyout: None,
            tabs_panel: Default::default(),
            last_color: None,
            last_gradient: None,
            stroke_front: false,
            effects_level: designcraft_doc::Level::Object,
            effects_levels: vec![designcraft_doc::Level::Object],
            effects_levels_anchor: None,
            effects_level_seen: (false, false),
            effects_level_doc: None,
        }
    }
}

impl UiState {
    /// The guides the canvas draws, which are also those Print Visible Guides prints: none outside the Normal screen mode,
    /// and the baseline grid only along with the others.
    pub(crate) fn shown_guides(&self) -> ShownGuides {
        let rulers = self.guides && self.screen_mode == ScreenMode::Normal;
        ShownGuides { rulers, baseline_grid: rulers && self.baseline_grid }
    }

    /// Copies the live view switches into the snap engine's view.
    pub fn snap_view(&self) -> SnapView {
        SnapView {
            snap_to_guides: self.snap_to_guides,
            snap_to_document_grid: self.snap_to_document_grid,
            // Ruler guides are drawn only in the normal view; the preview modes hide them (#4263).
            show_guides: self.guides && self.screen_mode == ScreenMode::Normal,
            smart_guides: self.smart_guides,
            align_edges: self.align_edges,
            align_centers: self.align_centers,
            smart_dimensions: self.smart_dimensions,
            smart_spacing: self.smart_spacing,
            zone_px: self.snap_zone,
            guides_locked: self.guides_locked,
        }
    }

    /// Moves the Effects panel's current level with the selection, whose levels are `available`: to Text when a text
    /// selection starts (`text`), to Graphic when a content selection starts (`content`), and to Object (or the only
    /// level there is) when the selection lacks the current one. A change leaves that level the only one selected;
    /// otherwise the selected levels the selection lacks drop out. True when the level changed, for the panel to say so.
    /// In another document than last time (`doc`, its `identity_epoch`) the state starts over at Object, unannounced.
    pub(crate) fn follow_effects_level(&mut self, doc: Option<u64>, text: bool, content: bool, available: &[designcraft_doc::Level]) -> bool {
        use designcraft_doc::Level;
        if doc != self.effects_level_doc {
            self.effects_level_doc = doc;
            self.select_effects_level(Level::Object);
            self.effects_level_seen = (false, false);
        }
        let before = self.effects_level;
        let (was_text, was_content) = self.effects_level_seen;
        self.effects_level_seen = (text, content);
        if available.is_empty() {
            return false;
        }
        if text && !was_text && available.contains(&Level::Text) {
            self.effects_level = Level::Text;
        } else if content && !was_content && available.contains(&Level::Graphic) {
            self.effects_level = Level::Graphic;
        }
        if !available.contains(&self.effects_level) {
            self.effects_level = if available.contains(&Level::Object) { Level::Object } else { available[0] };
        }
        let changed = self.effects_level != before;
        if changed || !self.effects_levels.contains(&self.effects_level) {
            self.select_effects_level(self.effects_level);
        } else {
            self.effects_levels.retain(|l| available.contains(l));
        }
        changed
    }

    /// Makes `level` the Effects panel's current level and its only selected one.
    pub(crate) fn select_effects_level(&mut self, level: designcraft_doc::Level) {
        self.effects_level = level;
        self.effects_levels = vec![level];
        self.effects_levels_anchor = Some(level);
    }

    /// Forgets a text or content selection that has ended, so the next one moves the Effects level again, also while
    /// neither the Effects panel nor its dialog calls [`Self::follow_effects_level`].
    pub(crate) fn effects_selection_ended(&mut self, text: bool, content: bool) {
        self.effects_level_seen.0 &= text;
        self.effects_level_seen.1 &= content;
    }
}

/// Per-document view: zoom (screen points per document point) and the canvas point at the
/// top-left of the canvas area.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct View {
    pub zoom: f64,
    pub origin: Point,
    pub fitted: bool,
    /// View › Rotate Spread: quarter turns clockwise (0–3).
    pub rotation: u8,
}

impl Default for View {
    fn default() -> Self {
        View { zoom: 0.5, origin: Point::new(-100.0, -100.0), fitted: false, rotation: 0 }
    }
}

/// The page a press on the canvas or a jump made the target in one view: the page Add Page, Paste
/// and the page box refer to, while [`crate::canvas::current_page`] still holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PageTarget {
    pub page: designcraft_doc::PageId,
    /// The spread that was in the middle of the view when the page was targeted.
    pub centre: designcraft_doc::SpreadId,
    /// Picked in the Pages panel and not on the canvas, so scrolling away doesn't give it up.
    pub kept: bool,
}

/// What the canvas texture currently shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    /// (doc uid, doc pointer, revision, preview).
    pub doc: (u64, u64, u64, bool),
    /// Parent and document spreads have different canvas placement and content.
    pub editing_parents: bool,
    /// Pasteboard layout revision: changes when a spread's pasteboard enlarges or shrinks.
    pub pasteboard_revision: u64,
    /// The hidden spreads that have no place on the canvas, as a hash: the others move up.
    pub left_out: u64,
    /// Canvas point at the texture's top-left, zoom, and texture size in screen points.
    pub origin: Point,
    pub zoom: f64,
    pub size: (f32, f32),
    /// [`designcraft_render::images::generation`] when rendered.
    pub images: u64,
    /// The render drew images still decoding (or stand-ins for them): it is rendered again once
    /// the generation moves past [`Shown::images`]. A render with every image drawn is kept, so
    /// decodes for other views (the Pages panel's thumbnails) don't render the canvas again.
    pub images_pending: bool,
    /// [`designcraft_doc::asset_data::link_generation`] when rendered: a linked file found again
    /// replaces the proxy drawn for it.
    pub links: u64,
}

impl CanvasCache {
    pub fn new() -> Self {
        let mut renderer = designcraft_render::Renderer::new();
        renderer.threads = designcraft_render::default_threads();
        CanvasCache {
            renderer,
            texture: None,
            shown: None,
            pending: None,
            token: 0,
            #[cfg(not(target_arch = "wasm32"))]
            worker: None,
            worker_started: false,
            last_ms: 0.0,
            shown_doc: None,
            pending_doc: None,
            display_key: None,
            patcher: designcraft_render::Renderer::new(),
            patches: 0,
            separations: separations::Preview::default(),
            images: (0, f64::NEG_INFINITY),
            pixels: None,
            pixels_generation: 0,
        }
    }
}

impl Default for CanvasCache {
    fn default() -> Self {
        Self::new()
    }
}

pub struct CanvasCache {
    pub renderer: designcraft_render::Renderer,
    pub texture: Option<egui::TextureHandle>,
    pub shown: Option<Shown>,
    /// The request in flight on the worker.
    pub pending: Option<(u64, Shown)>,
    pub token: u64,
    #[cfg(not(target_arch = "wasm32"))]
    pub worker: Option<render_worker::Worker>,
    pub worker_started: bool,
    pub last_ms: f64,
    /// The document the texture shows (to repaint only what an edit changed).
    pub shown_doc: Option<std::sync::Arc<designcraft_doc::Document>>,
    /// Document of the request in flight.
    pub pending_doc: Option<std::sync::Arc<designcraft_doc::Document>>,
    /// Display options the texture and the request in flight were rendered with.
    pub display_key: Option<canvas::DisplayKey>,
    /// Renders damaged regions (its own context: region sizes vary).
    pub patcher: designcraft_render::Renderer,
    /// Partial repaints / full renders since start (perf readout).
    pub patches: u64,
    /// View › Separations Preview: the visible spreads' plates.
    pub separations: separations::Preview,
    /// The [`designcraft_render::images::generation`] the canvas renders with, and when it took
    /// it (ms): finished background decodes are taken up in batches, one render for many.
    pub images: (u64, f64),
    /// The pixels the canvas texture shows (full resolution, as uploaded), and a counter that
    /// changes with them: a text highlight inverts what it covers from these, without rendering.
    pub pixels: Option<std::sync::Arc<designcraft_render::Rendered>>,
    pub pixels_generation: u64,
}

#[derive(Default, Clone, Copy, Debug, Serialize)]
pub struct Perf {
    pub frame_ms: f64,
    pub render_ms: f64,
    pub fps: f64,
}

#[cfg(test)]
mod tests {
    use super::UiState;
    use designcraft_doc::Level;

    /// The Effects level is session state of one open document: the same document keeps the chosen level, and
    /// another one (or the same file closed and reopened, which gets a new identity) starts at Object.
    #[test]
    fn the_effects_level_starts_at_object_in_another_document() {
        let mut ui = UiState::default();
        let all = [Level::Object, Level::Stroke, Level::Fill, Level::Text];
        ui.follow_effects_level(Some(1), false, false, &all);
        ui.select_effects_level(Level::Fill);
        assert!(!ui.follow_effects_level(Some(1), false, false, &all));
        assert_eq!(ui.effects_level, Level::Fill, "the same document keeps the chosen level");
        assert!(!ui.follow_effects_level(Some(2), false, false, &all), "the reset is not announced as a level change");
        assert_eq!(ui.effects_level, Level::Object);
        assert_eq!(ui.effects_levels, vec![Level::Object]);
    }
}
