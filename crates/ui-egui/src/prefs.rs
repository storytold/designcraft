//! Compatibility recovery at the saved-preferences boundary. Command deserialization stays strict.

use craft_behavior::dock::{Layout, Location};
use serde_json::{Value, json};

pub mod sync;

use crate::{HiddenPanels, SavedWorkspace, UiState, panel_docking};

/// Saved preferences, and whether reading them discarded anything.
pub struct ReadPreferences {
    pub ui: UiState,
    /// False when unreadable docking data, or an old layout that could not be converted, was
    /// dropped. The caller keeps the file it read instead of overwriting it.
    pub intact: bool,
}

impl UiState {
    /// Read saved preferences, discarding only unreadable optional docking metadata.
    /// A layout from a newer craft-ui version must not reset unrelated settings or named workspaces.
    pub fn from_preferences_json(bytes: &[u8]) -> serde_json::Result<Self> {
        Self::read_preferences(bytes).map(|read| read.ui)
    }

    /// [`Self::from_preferences_json`], also reporting whether anything was discarded. Layouts
    /// saved before the canvas joined the panel layout are converted (see
    /// [`panel_docking::from_dock_only`]); that is not a loss, unless one cannot be converted.
    pub fn read_preferences(bytes: &[u8]) -> serde_json::Result<ReadPreferences> {
        let mut saved: Value = serde_json::from_slice(bytes)?;
        let mut intact = recover_docking(&mut saved);
        // Panels and tools had one command id with their id in its params; each has an id of its own now.
        migrate_shortcut_keys(&mut saved);
        // The preset as saved: the compression migration may mark it Custom, but the flattener
        // migration goes by the preset the file was saved with.
        let saved_preset = saved.pointer("/pdfExport/preset").and_then(Value::as_str).map(str::to_owned);
        migrate_pdf_compression(&mut saved);
        // Shortcut sets this version cannot read load as none (`lenient_sets`): keep the file.
        intact &= saved.get("shortcutSets").is_none_or(|v| v.is_null() || serde_json::from_value::<craft_keymap::Profiles>(v.clone()).is_ok());
        for list in ["customWorkspaces", "workspaceLayouts"] {
            if let Some(workspaces) = saved.get_mut(list).and_then(Value::as_array_mut) {
                for workspace in workspaces {
                    intact &= recover_docking(workspace);
                }
            }
        }
        let mut ui: UiState = serde_json::from_value(saved)?;
        // Earlier versions kept only `brightness`; read it into the theme fields once.
        ui.theme.migrate(ui.brightness);
        ui.story_editor_style_width = crate::story_editor::style_column_width(ui.story_editor_style_width);
        clear_stale_open_panels(&mut ui);
        let saved_preset = saved_preset.unwrap_or_else(|| crate::PdfExportSettings::default().preset);
        migrate_pdf_export(&mut ui.pdf_export, &saved_preset, &ui.flattener);
        if ui.workspaces_version < crate::state::WORKSPACES_VERSION {
            reset_built_in_workspaces(&mut ui);
            ui.workspaces_version = crate::state::WORKSPACES_VERSION;
        }
        intact &= migrate(&mut ui.docking, &mut ui.floating, &ui.docking_hidden, ui.dock_expanded, ui.icon_groups.as_deref(), ui.rail.as_deref());
        for workspace in ui.custom_workspaces.iter_mut().chain(&mut ui.workspace_layouts) {
            let SavedWorkspace { docking, floating, docking_hidden, dock_expanded, icon_groups, rail, .. } = workspace;
            intact &= migrate(docking, floating, docking_hidden, *dock_expanded, icon_groups.as_deref(), rail.as_deref());
        }
        Ok(ReadPreferences { ui, intact })
    }
}

/// The command keys of earlier versions in the saved shortcuts, `shortcutsMore` and shortcut sets become the keys the panels' and
/// tools' commands have now (`keys::migrated_key`), so a saved ui.json keeps every binding.
fn migrate_shortcut_keys(saved: &mut Value) {
    let Some(fields) = saved.as_object_mut() else { return };
    for field in ["shortcuts", "shortcutsMore"] {
        if let Some(overrides) = fields.get_mut(field) {
            crate::keys::migrate_overrides_value(overrides);
        }
    }
    if let Some(sets) = fields.get_mut("shortcutSets") {
        crate::keys::migrate_sets_value(sets);
    }
}

/// `UiState::shortcuts` in ui.json. `shortcuts` maps each changed command to its first
/// shortcut (`""` for none): the map of one text per command that earlier DesignCraft versions
/// read, and fail on with anything else, which drops the whole file. A command's further
/// shortcuts go in `shortcutsMore` (command → texts), which those versions ignore. Loading
/// appends them to the command's entry in `shortcuts`; extra shortcuts for a command missing
/// there are ignored, because an earlier version that saved the file left that command at its
/// defaults. `shortcuts` also loads in the shared keymap's array form, which the first builds
/// on it wrote.
pub(crate) mod saved_shortcuts {
    use std::collections::BTreeMap;

    use craft_keymap::{MAX_BINDINGS, Overrides};
    use serde::ser::SerializeMap;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(overrides: &Overrides, serializer: S) -> Result<S::Ok, S::Error> {
        let mut first = BTreeMap::new();
        let mut more = BTreeMap::new();
        for (command, texts) in overrides.iter() {
            // A blank text is no shortcut, as `""` is in the map.
            let mut texts = texts.iter().map(String::as_str).filter(|t| !t.trim().is_empty());
            first.insert(command, texts.next().unwrap_or_default());
            let rest: Vec<&str> = texts.collect();
            if !rest.is_empty() {
                more.insert(command, rest);
            }
        }
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("shortcuts", &first)?;
        if !more.is_empty() {
            map.serialize_entry("shortcutsMore", &more)?;
        }
        map.end()
    }

    // `Overrides` loads leniently (never fails), so neither field can make ui.json unreadable.
    #[derive(Default, Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    struct Saved {
        shortcuts: Overrides,
        shortcuts_more: Overrides,
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Overrides, D::Error> {
        let Saved { mut shortcuts, shortcuts_more } = Saved::deserialize(deserializer)?;
        for (command, rest) in shortcuts_more.iter() {
            let Some(first) = shortcuts.get(command) else { continue };
            let texts: Vec<String> = first.iter().chain(rest).take(MAX_BINDINGS).cloned().collect();
            shortcuts.insert(command, texts);
        }
        Ok(shortcuts)
    }
}

/// `UiState::shortcut_sets`: anything that does not read as shortcut sets (a later format, a
/// hand edit) loads as none, keeping the rest of ui.json and the `shortcuts` the keymap uses.
pub(crate) fn lenient_sets<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<craft_keymap::Profiles, D::Error> {
    let value = <Value as serde::Deserialize>::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

/// Files from before the canvas joined the panel layout saved the flyout open at quit as
/// `openPanel`. No built-in workspace opens a panel below Properties · Pages · Layers, so none
/// stays.
fn clear_stale_open_panels(ui: &mut UiState) {
    for workspace in &mut ui.custom_workspaces {
        workspace.open_panel = None;
    }
    ui.open_panel = None;
}

/// Export PDF settings saved with an earlier Compression shape: a boolean Bicubic Downsampling becomes `bicubic` or
/// `none`, and Image Quality `lossless` becomes ZIP compression at quality `maximum`. Settings with no Compression fields
/// at all (saved before the section existed) take them from the preset they name, or from the print values for Custom,
/// so they don't name a preset while holding other values. With `compressImages` on, colour and grey are JPEG at quality
/// `high`.
pub(crate) fn migrate_pdf_compression(saved: &mut Value) {
    let Some(pdf) = saved.get_mut("pdfExport").and_then(Value::as_object_mut) else { return };
    if crate::dialogs::fill_legacy_pdf_compression(pdf) {
        return;
    }
    for class in ["color", "gray", "mono"] {
        if let Some(on) = pdf.get(&format!("{class}Downsample")).and_then(Value::as_bool) {
            pdf.insert(format!("{class}Downsample"), json!(if on { "bicubic" } else { "none" }));
        }
        if class == "mono" || pdf.contains_key(&format!("{class}Compression")) {
            continue;
        }
        let quality = pdf.get(&format!("{class}Quality")).and_then(Value::as_str).unwrap_or("maximum").to_owned();
        let lossless = quality == "lossless";
        pdf.insert(format!("{class}Compression"), json!(if lossless { "zip" } else { "jpeg" }));
        if lossless {
            pdf.insert(format!("{class}Quality"), json!("maximum"));
        }
    }
}

/// Earlier versions seeded `"Screen and Email"` with `"low"` and left `flatten` untouched when
/// switching to `"Desktop Printing"`, `"Commercial Printing"`, `"PDF/X-4"`, or `"PDF/A-2b"`, so
/// a flattener active at the time was saved alongside those preset names. Align saved named
/// presets with their preset flattener on load and mark it chosen while leaving `"Custom"`
/// untouched (and keeping an explicit matching non-empty global flattener, such as `"high"` with
/// `"PDF/X-1a:2003"`, active for scripted `app.exportPdf`). `saved_preset` is the preset the
/// file names, which `pdf.preset` may no longer be.
fn migrate_pdf_export(pdf: &mut crate::PdfExportSettings, saved_preset: &str, global_flattener: &str) {
    // Screen and Email converts to sRGB. Settings saved before it did name the preset only when
    // untouched since it was picked, with whatever conversion was set before, so they take it,
    // also when the compression migration has marked them Custom.
    if saved_preset == "Screen and Email"
        && (matches!(pdf.color_conversion.as_str(), "" | "none") || pdf.destination.trim() != designcraft_color::cms::SRGB)
    {
        pdf.color_conversion = "destination".into();
        pdf.destination = designcraft_color::cms::SRGB.into();
    }
    let flatten = match saved_preset {
        "Desktop Printing" | "Commercial Printing" | "Screen and Email" | "PDF/X-4" | "PDF/A-2b" => "",
        "PDF/X-1a:2003" => "high",
        _ => return,
    };
    if pdf.uses_global_flatten() && !global_flattener.is_empty() && global_flattener == flatten {
        return;
    }
    pdf.flatten = flatten.into();
    pdf.flatten_chosen = true;
}

/// Drop docking data this version cannot read. True when nothing was dropped.
fn recover_docking(saved: &mut Value) -> bool {
    let Some(fields) = saved.as_object_mut() else { return true };
    let mut intact = true;
    if fields.get("docking").is_some_and(|value| serde_json::from_value::<Option<Layout<String>>>(value.clone()).is_err()) {
        fields.remove("docking");
        intact = false;
    }
    if let Some(hidden) = fields.get_mut("dockingHidden") {
        // `[[panel, location], …]`, or an object keyed by panel from older files.
        if let Some(entries) = hidden.as_array_mut() {
            let before = entries.len();
            entries.retain(|entry| serde_json::from_value::<(String, Location<String>)>(entry.clone()).is_ok());
            intact &= entries.len() == before;
        } else if let Some(entries) = hidden.as_object_mut() {
            let before = entries.len();
            entries.retain(|_, value| serde_json::from_value::<Location<String>>(value.clone()).is_ok());
            intact &= entries.len() == before;
        } else {
            fields.remove("dockingHidden");
            intact = false;
        }
    }
    intact
}

/// Preferences saved with an earlier generation of the built-in workspaces, whose panels differ:
/// - The window's built-in workspace, customized, shows as Reset Workspace shows it (v0.22 saved
///   Essentials and Advanced with a rail of every panel), keeping the bars Preferences sets.
/// - Not customized, it shows its own groups beside the open column (v0.22 saved Typography's
///   earlier groups, collapsed to icons).
/// - A layout from before the canvas joined the panel layout keeps its groups; `migrate` converts
///   it, with the workspace's own groups when the file names none.
///
/// Arrangements remembered for the other built-in workspaces are forgotten. Custom workspaces stay.
fn reset_built_in_workspaces(ui: &mut UiState) {
    let customs: Vec<String> = ui.custom_workspaces.iter().map(|w| w.name.clone()).collect();
    let built_in = |name: &str| crate::menus::WORKSPACES.contains(&name) && !customs.iter().any(|c| c == name);
    ui.workspace_layouts.retain(|w| !built_in(&w.name));
    if !built_in(&ui.workspace) {
        return;
    }
    let groups =
        || crate::menus::workspace_groups(&ui.workspace).map(|groups| groups.iter().map(|g| g.iter().map(ToString::to_string).collect()).collect());
    match &ui.docking {
        None => (ui.icon_groups, ui.rail, ui.dock_expanded) = (groups(), None, true),
        Some(layout) if panel_docking::dock_only(layout) => {
            if ui.icon_groups.is_none() && ui.rail.is_none() {
                ui.icon_groups = groups();
            }
        }
        Some(_) => crate::menus::run::reset_built_in_workspace(ui),
    }
}

/// Convert a layout saved before the canvas joined the panel layout. One that cannot be
/// converted gives way to the workspace's default layout, which the workspace fields
/// (`dockTab`, `openPanel`, `floating`, `dockExpanded`, `iconGroups`, `rail`) still describe. False when
/// a layout was dropped that way.
fn migrate(
    docking: &mut Option<Layout<String>>,
    floating: &mut Vec<(String, [f32; 2])>,
    hidden: &HiddenPanels,
    dock_expanded: bool,
    icon_groups: Option<&[Vec<String>]>,
    rail: Option<&[Vec<String>]>,
) -> bool {
    let Some(old) = docking.as_ref().filter(|layout| panel_docking::dock_only(layout)) else { return true };
    *docking = panel_docking::from_dock_only(old, hidden.keys(), dock_expanded, icon_groups, rail);
    if docking.is_some() {
        // The converted layout holds the floating dock panels.
        floating.retain(|(id, _)| crate::dock::float_only(id));
    }
    docking.is_some()
}

#[cfg(test)]
mod tests;
