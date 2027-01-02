use super::{Align, DesignApp, FIELD_H, Tokens, Ui, Value, block, full_width, json, sub, text_attrs, units};

pub fn character_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::character_panel(app, ui)
}

/// Opens the Typography panel, or brings it to the front when it is already open.
pub fn show_typography_panel(app: &mut DesignApp) {
    let _ = app.run("window.panel", json!({"panel": "typography"}));
}

/// The icon and tooltip of a Paragraph Direction button (`leftToRight` or `rightToLeft`).
pub(crate) fn direction_icon(dir: &str) -> (&'static str, &'static str) {
    if dir == "rightToLeft" { ("pdir-rtl", "Right-to-Left Paragraph Direction") } else { ("pdir-ltr", "Left-to-Right Paragraph Direction") }
}

/// Left alignment for right, right for left (including justified last lines); other alignments stay.
/// The Paragraph panel, Properties and Control bar switch a paragraph's direction through
/// type.para's `mirrorAlign`, which applies the same mapping to each selected paragraph.
pub(crate) fn mirrored_align(a: Align) -> Align {
    match a {
        Align::Left => Align::Right,
        Align::Right => Align::Left,
        Align::LeftJustified => Align::RightJustified,
        Align::RightJustified => Align::LeftJustified,
        a => a,
    }
}

/// The paragraph alignments in InDesign's order, with their icons.
const PARA_ALIGNS: [(Align, &str); 9] = [
    (Align::Left, "palign-left"),
    (Align::Center, "palign-center"),
    (Align::Right, "palign-right"),
    (Align::LeftJustified, "palign-justify-left"),
    (Align::CenterJustified, "palign-justify-center"),
    (Align::RightJustified, "palign-justify-right"),
    (Align::FullyJustified, "palign-justify-all"),
    (Align::TowardsSpine, "palign-spine-towards"),
    (Align::AwayFromSpine, "palign-spine-away"),
];

/// Space Between Paragraphs Using Same Style's presets (pt), after Ignore.
const SAME_STYLE_SPACING: &[f64] = &[0.0, 3.0, 6.0, 9.0, 12.0, 18.0, 24.0];

/// The Paragraph panel's indent and spacing rows: icon, name and attribute, left and right.
const PARA_ROWS: [((&str, &str, &str), (&str, &str, &str)); 3] = [
    (("indent-left", "Left Indent", "leftIndent"), ("indent-right", "Right Indent", "rightIndent")),
    (("indent-first", "First Line Left Indent", "firstLineIndent"), ("indent-last", "Last Line Right Indent", "lastLineIndent")),
    (("space-before", "Space Before", "spaceBefore"), ("space-after", "Space After", "spaceAfter")),
];

/// Shading and Border: the on attribute, the colour attribute, the label, the dialog button's icon, the dialog tab and
/// the colour field's name.
const PARA_DECORATIONS: [(&str, &str, &str, &str, &str, &str); 2] = [
    ("shadingOn", "shadingColor", "Shading", "para-shading", "shading", "Paragraph Shading"),
    ("borderOn", "borderColor", "Border", "para-border", "border", "Paragraph Border"),
];

/// Do Not Align and Align to Baseline Grid: icon, name, whether it stands for aligned, and the `gridAlign` it sets.
const GRID_BUTTONS: [(&str, &str, bool, &str); 2] =
    [("grid-none", "Do Not Align to Baseline Grid", false, "none"), ("grid-baseline", "Align to Baseline Grid", true, "allLines")];

/// The Paragraph panel, laid out as InDesign's: the alignment buttons in groups of 3, 4 and 2;
/// indents, spacing and drop cap fields by their icons in two columns; Shading and Border with
/// their colours; Hyphenate and the baseline grid buttons. The rest (composer, grid and ragged
/// lines options, the paragraph dialogs) is in the panel menu on the panel's tab strip ([`paragraph_menu_rows`]).
pub fn paragraph_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::paragraph_panel(app, ui)
}

/// What a Paragraph panel menu row does: set paragraph attributes, or run a command (which opens its dialog).
#[derive(Clone, Debug, PartialEq)]
enum ParagraphAction {
    /// `type.para` with these attributes.
    Attrs(Value),
    /// `type.para` setting this paragraph direction, mirroring each selected paragraph's alignment.
    Direction(&'static str),
    /// The menu command with this id.
    Command(&'static str),
    /// Nothing: the row stands for what the paragraph already has (the current direction).
    Nothing,
    /// A row the app does not do yet.
    Unsupported,
}

/// A Paragraph panel menu row: its label, check, whether it can run, its shortcut text and what it does.
struct ParagraphRow {
    label: &'static str,
    checked: Option<bool>,
    enabled: bool,
    shortcut: Option<String>,
    action: ParagraphAction,
    /// The rows of its submenu: a row with any opens it and runs nothing itself.
    submenu: Vec<ParagraphRow>,
}

/// The Paragraph panel menu, in the order of InDesign's, in groups set off by separators.
fn paragraph_menu_rows(app: &DesignApp, p: &Value) -> Vec<Vec<ParagraphRow>> {
    let row = |label, checked, enabled, action| ParagraphRow { label, checked, enabled, shortcut: None, action, submenu: Vec::new() };
    // Hanging Type and Kinsoku Type, each a submenu, lead the menu under Show CJK Features (as InDesign's).
    let composition = {
        use crate::dialogs::style_cjk::{KINSOKU_HANGS, KINSOKU_TYPES, kinsoku_type_value};
        let hang = p["kinsokuHang"].as_str().unwrap_or("none");
        let kind = kinsoku_type_value(p["kinsokuType"].as_str().unwrap_or_default());
        [("Hanging Type:", "kinsokuHang", hang, KINSOKU_HANGS), ("Kinsoku Type:", "kinsokuType", kind, KINSOKU_TYPES)]
            .into_iter()
            .map(|(label, key, current, options)| ParagraphRow {
                submenu: options.iter().map(|&(v, l)| row(l, Some(v == current), true, ParagraphAction::Attrs(json!({key: v})))).collect(),
                ..row(label, None, true, ParagraphAction::Nothing)
            })
            .collect::<Vec<_>>()
    };
    let composers: Vec<ParagraphRow> = composer_entries(&p["composer"], &p["worldReady"])
        .into_iter()
        .map(|(label, selected, set)| row(label, Some(selected), true, ParagraphAction::Attrs(set)))
        .collect();
    let grid = p["gridAlign"].as_str().unwrap_or("none");
    let balance = p["balanceRagged"].as_bool().unwrap_or(false);
    // Story-wide Optical Margin Alignment is in the Story panel.
    let ignore = p["ignoreOpticalMargin"].as_bool().unwrap_or(false);
    let options = vec![
        row(
            "Only Align First Line to Grid",
            Some(grid == "firstLineOnly"),
            grid != "none",
            ParagraphAction::Attrs(json!({"gridAlign": if grid == "firstLineOnly" { "allLines" } else { "firstLineOnly" }})),
        ),
        row("Balance Ragged Lines", Some(balance), true, ParagraphAction::Attrs(json!({"balanceRagged": !balance}))),
        row("Ignore Optical Margin", Some(ignore), true, ParagraphAction::Attrs(json!({"ignoreOpticalMargin": !ignore}))),
    ];
    let dialogs = [
        ("Justification…", "app.justificationDialog"),
        ("Keep Options…", "app.keepOptionsDialog"),
        ("Span Columns…", "app.spanColumnsDialog"),
        ("Hyphenation…", "app.hyphenationDialog"),
        ("Drop Caps and Nested Styles…", "app.nestedStylesDialog"),
        ("GREP Styles…", "app.grepStylesDialog"),
        ("Paragraph Rules…", "app.paragraphRulesDialog"),
        ("Paragraph Borders and Shading…", "app.paragraphBordersDialog"),
    ]
    .into_iter()
    .map(|(label, id)| ParagraphRow {
        label,
        checked: None,
        enabled: true,
        shortcut: crate::menus::shortcut_of(app, id).map(|sc| crate::menus::shortcut_text(&sc)),
        action: ParagraphAction::Command(id),
        submenu: Vec::new(),
    })
    .collect();
    // Restart Numbering at 1, or Continue Numbering from the paragraph before, for a numbered list.
    let numbered = p["listType"].as_str() == Some("numbers");
    let restarts = p["startAt"].is_u64();
    let restart = match (numbered, restarts) {
        (false, _) => "Restart/Continue Numbering",
        (true, false) => "Restart Numbering",
        (true, true) => "Continue Numbering",
    };
    let lists = vec![
        row("Bullets and Numbering…", None, true, ParagraphAction::Command("app.bulletsNumberingDialog")),
        row(restart, None, numbered, ParagraphAction::Attrs(json!({"startAt": if restarts { Value::Null } else { json!(1) }}))),
        row("Convert Bullets and Numbering to Text", None, false, ParagraphAction::Unsupported),
        row("Define Lists…", None, true, ParagraphAction::Command("list.define")),
    ];
    // Paragraph Direction (World-Ready): switching also mirrors each selected paragraph's alignment.
    let rtl = p["direction"] == "rightToLeft";
    let direction = [(!rtl, "Left to Right", "leftToRight"), (rtl, "Right to Left", "rightToLeft")]
        .into_iter()
        .map(|(on, label, dir)| {
            let action = if on { ParagraphAction::Nothing } else { ParagraphAction::Direction(dir) };
            row(label, Some(on), true, action)
        })
        .collect();
    let mut groups = vec![composers, options, dialogs, lists, direction];
    if crate::cjk_features(app) {
        groups.insert(0, composition);
    }
    groups
}

/// Runs what a Paragraph panel menu row does; as a menu choice, a command opens its dialog. A UI command's dialog opens
/// by running it, which gives its refusal back (`select text or a text frame`); an engine command's dialog (Define
/// Lists…) opens through the menus' activation.
fn run_paragraph_action(app: &mut DesignApp, action: ParagraphAction) -> Result<Value, String> {
    match action {
        ParagraphAction::Attrs(attrs) => app.run("type.para", json!({"attrs": attrs})),
        ParagraphAction::Direction(dir) => app.run("type.para", json!({"attrs": {"direction": dir}, "mirrorAlign": true})),
        ParagraphAction::Command(id) if crate::menus::ui_label(id).is_some() => app.run(id, json!({})),
        ParagraphAction::Command(id) => {
            crate::menus::activate(app, id, &Value::Null);
            Ok(Value::Null)
        }
        ParagraphAction::Nothing => Ok(Value::Null),
        ParagraphAction::Unsupported => Err("not supported yet".into()),
    }
}

/// The UI command a Paragraph panel menu row fires: `{row}` runs the row whose English label is `row`, and
/// `{row, choice}` the row `choice` of the submenu `row`. The dock's menu on the panel's tab strip shows the rows of
/// [`paragraph_menu_rows`] as this command, one parameter set per row.
pub const MENU_COMMAND: &str = "window.paragraphMenu";

/// A Paragraph panel menu row as the dock's menu shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuEntry {
    /// The English label: the row's `row` parameter.
    pub(crate) row: &'static str,
    /// The label in the interface language.
    pub(crate) title: String,
    pub(crate) checked: Option<bool>,
    pub(crate) enabled: bool,
    pub(crate) shortcut: Option<String>,
    /// The English label of the submenu row this row is under, for a row of a submenu.
    pub(crate) parent: Option<&'static str>,
    /// The rows of its submenu: a row with any opens it and has no command of its own.
    pub(crate) submenu: Vec<MenuEntry>,
}

impl MenuEntry {
    fn command(&self) -> craft_keymap::CommandRef {
        let params = match self.parent {
            Some(parent) => json!({ "row": parent, "choice": self.row }),
            None => json!({ "row": self.row }),
        };
        craft_keymap::CommandRef::with_params(MENU_COMMAND, params)
    }

    fn of(lang: &str, r: ParagraphRow, parent: Option<&'static str>) -> MenuEntry {
        let title = crate::i18n::tr(lang, r.label);
        MenuEntry {
            row: r.label,
            // A submenu's name is the dialogs' field label in the translations, with its colon.
            title: if r.submenu.is_empty() { title } else { title.trim_end_matches([':', '\u{ff1a}']) }.to_owned(),
            checked: r.checked,
            enabled: r.enabled,
            shortcut: r.shortcut,
            parent,
            submenu: r.submenu.into_iter().map(|sub| MenuEntry::of(lang, sub, Some(r.label))).collect(),
        }
    }
}

/// The Paragraph panel menu rows for the selection. A dialog row can run when its command can in the menus. Without
/// text, a row that sets paragraph attributes has nothing to act on: it shows no check and is disabled.
fn menu_rows_for_selection(app: &mut DesignApp) -> Vec<Vec<ParagraphRow>> {
    let attrs = text_attrs(app);
    let p = attrs.as_ref().map_or(Value::Null, |a| a["para"].clone());
    let mut groups = paragraph_menu_rows(app, &p);
    for row in groups.iter_mut().flatten() {
        match row.action {
            ParagraphAction::Command(id) => row.enabled &= crate::menus::menu_enabled(app, id),
            _ if attrs.is_none() => {
                row.checked = None;
                row.enabled = false;
                for sub in &mut row.submenu {
                    sub.checked = None;
                    sub.enabled = false;
                }
            }
            _ => {}
        }
    }
    groups
}

/// The Paragraph panel menu for the selection, labelled in the interface language, in its groups.
pub fn panel_menu(app: &mut DesignApp) -> Vec<Vec<MenuEntry>> {
    let groups = menu_rows_for_selection(app);
    let lang = app.ui.language.clone();
    groups.into_iter().map(|group| group.into_iter().map(|r| MenuEntry::of(&lang, r, None)).collect()).collect()
}

/// The dock menu rows of `menu`: a command row each, with the shortcut of the dialog a row opens, a submenu row for a
/// row with a submenu, and a separator between groups.
pub fn panel_menu_rows(menu: &[Vec<MenuEntry>]) -> Vec<craft_ui_widgets::menu::PanelRow> {
    use craft_ui_widgets::menu::PanelRow;
    let mut rows = Vec::new();
    for group in menu.iter().filter(|g| !g.is_empty()) {
        if !rows.is_empty() {
            rows.push(PanelRow::Separator);
        }
        rows.extend(group.iter().map(|entry| match &entry.shortcut {
            _ if !entry.submenu.is_empty() => {
                let rows = entry.submenu.iter().map(|sub| PanelRow::Command(sub.command())).collect();
                PanelRow::SubmenuEnabled(entry.title.clone().into(), entry.enabled, rows)
            }
            Some(keys) => PanelRow::Shortcut(entry.command(), keys.clone().into()),
            None => PanelRow::Command(entry.command()),
        }));
    }
    rows
}

/// Puts each row of `menu` on the board's command states: its label, check and enabled state.
pub fn set_menu_states(menu: &[Vec<MenuEntry>], states: &mut craft_ui_widgets::runtime::commands::CommandStates) {
    use craft_ui_widgets::runtime::commands::CommandState;
    for entry in menu.iter().flatten().flat_map(|entry| std::iter::once(entry).chain(&entry.submenu)).filter(|entry| entry.submenu.is_empty()) {
        let state = CommandState::new().enabled(entry.enabled).title(entry.title.as_str());
        states.set(entry.command(), entry.checked.map_or(state.clone(), |on| state.checked(on)));
    }
}

/// The board's definition of [`MENU_COMMAND`], labelled in `lang`; the app runs it when a row fires it.
pub fn menu_command_def(lang: &str) -> craft_keymap::CommandDef {
    use craft_keymap::{CommandDef, CommandRef, Dispatch, Scope};
    CommandDef::new(CommandRef::new(MENU_COMMAND), crate::i18n::tr(lang, "Paragraph Panel Menu"), Scope::app()).with_dispatch(Dispatch::App)
}

/// Runs [`MENU_COMMAND`]: the row of the Paragraph panel menu whose English label is `params.row` (or the row
/// `params.choice` of that row's submenu), as the selection has it now. A row that is disabled, or one the menu does not
/// have, is refused; a row the app does not do yet says so.
pub fn run_menu_row(app: &mut DesignApp, params: &Value) -> Result<Value, String> {
    let Some(label) = params.get("row").and_then(Value::as_str) else {
        return Err("`row` must name a row of the Paragraph panel menu".into());
    };
    let groups = menu_rows_for_selection(app);
    let Some(row) = groups.into_iter().flatten().find(|r| r.label == label) else {
        return Err(format!("the Paragraph panel menu has no row {label:?} now"));
    };
    let (label, row) = match (params.get("choice").and_then(Value::as_str), row.submenu.is_empty()) {
        (None, true) => (label.to_owned(), row),
        (None, false) => return Err(format!("{label} is a submenu: `choice` must name one of its rows")),
        (Some(choice), _) => match row.submenu.into_iter().find(|r| r.label == choice) {
            Some(sub) => (format!("{label} {choice}"), sub),
            None => return Err(format!("the Paragraph panel menu has no row {choice:?} under {label:?} now")),
        },
    };
    if row.action == ParagraphAction::Unsupported {
        return Err(format!("{label} is not supported yet"));
    }
    if !row.enabled {
        return Err(format!("{label} is not available for the selection"));
    }
    run_paragraph_action(app, row.action)
}

/// The axes a slider can show: a malformed font's axis whose minimum lies above its maximum (or
/// isn't a number) is left out, since no value fits its range.
pub(super) fn usable_axes(axes: Vec<(String, String, f32, f32, f32)>) -> Vec<(String, String, f32, f32, f32)> {
    axes.into_iter().filter(|a| a.2 <= a.4).collect()
}

/// The slider step and the field's decimals for an axis: whole units, or hundredths for an axis
/// whose whole range is a few units (Skia's weight runs 0.48–3.2).
pub(super) fn axis_step(min: f32, max: f32) -> (f32, usize) {
    if max - min >= 10.0 { (1.0, 0) } else { (0.01, 2) }
}

/// The style for the axis values: `base {tag:value,…}`, each value to at most two decimals.
pub(super) fn variable_font_style(base: &str, values: &[(String, f32)]) -> String {
    let spec = values
        .iter()
        .map(|(t, v)| {
            let v = format!("{v:.2}");
            format!("{t}:{}", v.trim_end_matches('0').trim_end_matches('.'))
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("{base} {{{spec}}}")
}

/// The width of the axis sliders' value fields, so the sliders end at the same place.
const PANEL_FIELD_W: f32 = 52.0;

/// The caption font of the Character panel's rows.
fn caption_font() -> egui::FontId {
    egui::FontId::proportional(13.0)
}

/// The width of the widest of `labels` in the interface language: a column's caption cells.
fn caption_width(app: &DesignApp, ui: &Ui, labels: &[&str]) -> f32 {
    shown_caption_width(ui, labels.iter().map(|l| crate::i18n::tr(&app.ui.language, l)))
}

/// The width of the widest of `captions` as they are shown: a column's caption cells.
pub(in crate::panels::properties) fn shown_caption_width<'a>(ui: &Ui, captions: impl Iterator<Item = &'a str>) -> f32 {
    let t = Tokens::get(ui.ctx());
    captions
        .map(|caption| ui.painter().layout_no_wrap(caption.to_owned(), caption_font(), t.text).size().x)
        .fold(0.0, f32::max)
        // The framework's text takes its own room around a word: a caption cell as wide as the bare word wraps it.
        .ceil()
        + 4.0
}

/// The composer choices for a paragraph's `composer` and `worldReady` attributes (null: mixed,
/// which selects none), as InDesign offers them: the Paragraph and Single-line Composers and their
/// World-Ready forms, each setting both attributes. Under a Japanese composer, which is always
/// World-Ready (`ParaProps::is_world_ready`), its kind's two. Each: (label, selected, attributes).
pub(crate) fn composer_entries(composer: &Value, world_ready: &Value) -> Vec<(&'static str, bool, Value)> {
    let (single, [paragraph, single_line]) = composer_choice(composer.as_str());
    let known = !composer.is_null();
    if composer.as_str().is_some_and(|c| c.starts_with("japanese")) {
        return vec![
            ("Paragraph Composer", known && !single, json!({"composer": paragraph})),
            ("Single-line Composer", known && single, json!({"composer": single_line})),
        ];
    }
    let ready = world_ready.as_bool();
    let entry = |label, is_single: bool, is_ready: bool| {
        let selected = known && single == is_single && ready == Some(is_ready);
        (label, selected, json!({"composer": if is_single { single_line } else { paragraph }, "worldReady": is_ready}))
    };
    vec![
        entry("Paragraph Composer", false, false),
        entry("Single-line Composer", true, false),
        entry("World-Ready Paragraph Composer", false, true),
        entry("World-Ready Single-line Composer", true, true),
    ]
}

/// Whether `composer` (a paragraph's `composer` attribute) is a single-line composer, and the
/// paragraph and single-line composers of its kind (Japanese or not), for the composer choice.
fn composer_choice(composer: Option<&str>) -> (bool, [&'static str; 2]) {
    let single = matches!(composer, Some("singleLine" | "japaneseSingleLine"));
    let kind = if composer.is_some_and(|c| c.starts_with("japanese")) { ["japanese", "japaneseSingleLine"] } else { ["paragraph", "singleLine"] };
    (single, kind)
}

/// The Digits choices: (value, caption, sample of 0–3). The values are the file format's:
/// `arabic` is 0123, `hindi` the Arabic-Indic ٠١٢٣ and `farsi` the Persian/Urdu ۰۱۲۳; the captions
/// name them by the script's users.
pub const DIGIT_OPTIONS: [(&str, &str, &str); 5] =
    [("default", "Default", ""), ("arabic", "Arabic", "0123"), ("hindi", "Hindi", "٠١٢٣"), ("farsi", "Farsi", "۰۱۲۳"), ("native", "Native", "")];

/// A Digits choice as shown: its translated caption and a sample of the figures.
pub fn digit_label(lang: &str, o: (&str, &str, &str)) -> String {
    let name = crate::i18n::tr(lang, o.1);
    if o.2.is_empty() { name.to_string() } else { format!("{name}  {}", o.2) }
}

/// The least value a paragraph field takes: the first and last line indents may be negative (a
/// hanging line, a last line past the right indent), as in InDesign; the others not.
pub(crate) fn para_field_min(key: &str) -> f64 {
    if matches!(key, "firstLineIndent" | "lastLineIndent") { -10_000.0 } else { 0.0 }
}

/// The paragraph attributes a drop cap field sets to `v`: lines set while the paragraphs have no drop cap
/// characters (`no_chars`) also set one character, as lines alone set no drop cap.
pub(crate) fn drop_cap_attrs(key: &str, v: u64, no_chars: bool) -> Value {
    if key == "dropCapLines" && v > 0 && no_chars { json!({key: v, "dropCapChars": 1}) } else { json!({key: v}) }
}

/// What is announced when setting Lines also set the Characters: the field changes away from the focus.
pub(crate) const DROP_CAP_CHARS_SET: &str = "Characters set to 1";

/// Sets a drop cap field of the selected paragraphs to `v` through `type.para`; when that also sets Characters, says so
/// through the live region.
pub(crate) fn set_drop_cap(app: &mut DesignApp, ctx: &egui::Context, key: &str, v: u64) {
    let attrs = drop_cap_attrs(key, v, no_drop_cap_chars(app));
    let with_chars = key != "dropCapChars" && attrs.get("dropCapChars").is_some();
    if app.run("type.para", json!({"attrs": attrs})).is_ok() && with_chars {
        let message = crate::i18n::tr(&app.ui.language, DROP_CAP_CHARS_SET).to_string();
        craft_ui_widgets::contract::announce(ctx, message, craft_ui_widgets::contract::Politeness::Polite);
    }
}

/// Whether no selected paragraph has drop cap characters.
pub(crate) fn no_drop_cap_chars(app: &DesignApp) -> bool {
    app.session.selection_paras_all(|p| p.drop_cap_chars == 0)
}

/// The Character and Paragraph panels on the craft UI framework: every control a framework component over the engine commands.
mod framework {
    use super::{
        Align, DIGIT_OPTIONS, DesignApp, FIELD_H, GRID_BUTTONS, PANEL_FIELD_W, PARA_ALIGNS, PARA_DECORATIONS, PARA_ROWS, SAME_STYLE_SPACING, Ui,
        Value, axis_step, block, caption_width, digit_label, direction_icon, full_width, json, para_field_min, set_drop_cap, show_typography_panel,
        sub, text_attrs, units, usable_axes, variable_font_style,
    };
    use crate::framework_transform::{
        Letters, Number, Quantity, caption, check, choice, font_style_select, icon_button, icon_number, icon_toggle, letters_button, number_field,
        swatch_select,
    };
    use crate::framework_transform::{icon_tip, text_edit_target};
    use crate::panels::properties::text::framework::{kerning_field, language_select};
    use crate::panels::properties::text::{SCALES, TRACKING};
    use craft_behavior::EditEvent;
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _};
    use craft_ui_widgets::controls::disclosure::Disclosure;
    use craft_ui_widgets::value_drag::Slider;

    /// The width an icon and its gap take before the field it names.
    const ICON_W: f32 = 24.0;
    /// The room between the size and spacing fields and the scale and shift fields.
    const GROUP_GAP: f32 = 6.0;

    /// The type sizes the Leading list offers.
    const LEADING_SIZES: &[f64] = &[6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 18.0, 21.0, 24.0, 30.0, 36.0, 48.0, 60.0, 72.0];

    /// The id of the control `key` of the panel the `ui` shows.
    fn cid(ui: &Ui, key: impl std::hash::Hash + std::fmt::Debug) -> egui::Id {
        ui.scope_id().with(("typography-panels", key))
    }

    /// A caption in its cell: one line, centred on the field beside it, cut with an ellipsis where the cell is too narrow
    /// (a cell narrower than its word would otherwise wrap the word and show only its first line).
    fn cell_label(ui: &mut egui::Ui, at: Option<egui::Rect>, text: &str) {
        use craft_ui_widgets::display::{Elide, Text};
        match at {
            Some(at) => {
                Text::new(text.to_owned()).elide(Elide::End).show_at(ui, at);
            }
            None => caption(ui, None, text),
        }
    }

    /// A caption cell and a field after it on one row of `width` from `x` in block `b` at `y`: their rects.
    fn cells(b: egui::Rect, x: f32, y: f32, width: f32, label_w: f32) -> (egui::Rect, egui::Rect) {
        let field_w = (width - label_w - 6.0).max(40.0);
        (sub(b, x, y, label_w, FIELD_H), sub(b, x + label_w + 6.0, y, field_w, FIELD_H))
    }

    pub(super) fn character_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
        let Some(a) = text_attrs(app) else {
            caption(ui, None, crate::i18n::tr(&app.ui.language, "Select text or a text frame."));
            return;
        };
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let c = a["chars"].clone();
        let fam = c["fontFamily"].as_str().unwrap_or("").to_string();
        let sty = c["fontStyle"].as_str().unwrap_or("").to_string();
        let row = FIELD_H + 5.0;
        let b = block(ui, 2.0 * row);
        let id = cid(ui, "font-family");
        crate::panels::font_family_field(app, ui, id, &fam, sub(b, 0.0, 0.0, 220.0, FIELD_H));
        let id = cid(ui, "font-style");
        if let Some(style) = font_style_select(app, ui, Some(sub(b, 0.0, row, 220.0, FIELD_H)), id, &fam, &sty) {
            let _ = app.run("type.char", json!({"attrs": {"fontStyle": style}}));
        }
        variable_font_axes(app, ui, &fam, &sty);
        let target = text_edit_target(app);
        icon_fields(app, ui, &a, target);
        // Language (hyphenation, spelling and typographer's quotes follow it), and Digits (World-Ready): how the
        // figures 0-9 are drawn.
        let label_w = caption_width(app, ui, &["Language", "Digits"]);
        let b = block(ui, 2.0 * row);
        let current = c["language"].as_str().unwrap_or("English: USA").to_string();
        let (cap, field) = cells(b, 0.0, 0.0, label_w + 6.0 + 170.0, label_w);
        cell_label(ui, Some(cap), &tr("Language"));
        let id = cid(ui, "language");
        language_select(app, ui, Some(field), id, &current);
        let digits = c["digits"].as_str().unwrap_or("default").to_string();
        let (cap, field) = cells(b, 0.0, row, label_w + 6.0 + 150.0, label_w);
        cell_label(ui, Some(cap), &tr("Digits"));
        let choices: Vec<(&'static str, String)> = DIGIT_OPTIONS.iter().map(|o| (o.0, digit_label(&lang, *o))).collect();
        let held = DIGIT_OPTIONS.iter().find(|o| o.0 == digits).map_or(DIGIT_OPTIONS[0].0, |o| o.0);
        let id = cid(ui, "digits");
        if let Some(d) = choice(ui, Some(field), id, &tr("Digits"), Some(held), &choices, None) {
            let _ = app.run("type.char", json!({"attrs": {"digits": d}}));
        }
        // The text colour.
        if let Some(doc) = app.session.active().map(|d| d.doc.clone()) {
            let label_w = caption_width(app, ui, &["Color:"]);
            let b = block(ui, row);
            let (cap, field) = cells(b, 0.0, 0.0, label_w + 6.0 + 180.0, label_w);
            cell_label(ui, Some(cap), &tr("Color:"));
            let id = cid(ui, "fill");
            if let Some(n) = swatch_select(ui, Some(field), id, &tr("Color:"), &doc, c["fill"].as_str(), c["fill"].as_str()) {
                let _ = app.run("type.char", json!({"attrs": {"fill": n}}));
            }
        }
        // Bold and Italic pick the family's own styles (style linking); then the case and line buttons.
        let (weight, italic) = crate::panels::fonts(app).traits_of(&fam, &sty);
        let tip = |app: &DesignApp, name: &str, id: &str| {
            let name = crate::i18n::tr(&app.ui.language, name);
            match crate::menus::shortcut_of(app, id) {
                Some(sc) => format!("{name} ({})", crate::menus::shortcut_text(&sc)),
                None => name.to_string(),
            }
        };
        let caps = c["capitalization"].as_str() == Some("allCaps");
        let ul = c["underline"].as_bool().unwrap_or(false);
        let st = c["strikethrough"].as_bool().unwrap_or(false);
        let sup = c["position"].as_str() == Some("superscript");
        let buttons: [(&'static str, bool, String, bool, &'static str, Value); 6] = [
            ("B", false, tip(app, "Bold", "type.bold"), weight >= 650.0, "type.bold", json!({})),
            ("I", false, tip(app, "Italic", "type.italic"), italic, "type.italic", json!({})),
            ("TT", false, tr("All Caps"), caps, "type.char", json!({"attrs": {"capitalization": if caps { "normal" } else { "allCaps" }}})),
            ("U", false, tr("Underline"), ul, "type.char", json!({"attrs": {"underline": !ul}})),
            ("S", true, tr("Strikethrough"), st, "type.char", json!({"attrs": {"strikethrough": !st}})),
            ("T¹", false, tr("Superscript"), sup, "type.char", json!({"attrs": {"position": if sup { "normal" } else { "superscript" }}})),
        ];
        // OpenType follows the six buttons when the panel has the room for its word, and takes a row below them when not.
        let strip = 6.0 * 30.0;
        let wanted = caption_width(app, ui, &["OpenType"]) + 24.0;
        let beside = full_width(ui) - strip >= wanted;
        let b = block(ui, if beside { 22.0 } else { 22.0 + 4.0 + 22.0 });
        for (k, (text, struck, label, on, cmd, params)) in buttons.into_iter().enumerate() {
            let (at, id) = (sub(b, k as f32 * 30.0, 0.0, 26.0, 22.0), cid(ui, ("char-button", k)));
            if letters_button(ui, at, id, Letters { text, struck }, &label, on) {
                let _ = app.run(cmd, params);
            }
        }
        let id = cid(ui, "opentype");
        let at = if beside { sub(b, strip, 0.0, b.width() - strip, 22.0) } else { sub(b, 0.0, 26.0, wanted.max(80.0), 22.0) };
        let opentype = craft_ui_widgets::buttons::Button::new(tr("OpenType")).id(id).tooltip(tr("Show the Typography panel")).show_at(ui, at);
        if opentype.clicked() {
            show_typography_panel(app);
        }
        // Underline and Strikethrough Options, while the line is on.
        for (key, title) in [("underline", "Underline Options"), ("strikethrough", "Strikethrough Options")] {
            if !c[key].as_bool().unwrap_or(false) {
                continue;
            }
            line_options(app, ui, &c, key, &tr(title));
        }
        // Room under the last row, so the panel does not end at the window's edge.
        ui.add_space(8.0);
    }

    /// The size, spacing and shape fields, each a number field after its icon (the icon's tooltip and the field's
    /// accessible name are the field's name), two to a row: size and leading, kerning and tracking, then after a gap
    /// vertical and horizontal scale, baseline shift and skew. A panel too narrow for two keeps one field to a row in
    /// the same order. Every field's draft belongs to `target`, the text it was started for.
    fn icon_fields(app: &mut DesignApp, ui: &mut Ui, a: &Value, target: Option<egui::Id>) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let c = &a["chars"];
        let row = FIELD_H + 5.0;
        let col = (full_width(ui) - 10.0) / 2.0;
        // Two to a row while a field keeps 80 pt. The default dock column gives about 86, where the usual long values
        // ("(14.75 pt)", "Optical", "1000%", "-1234.5 pt") show whole beside the step arrows and list button; a
        // narrower field, or a longer value, cuts off the end of the value.
        let two = col - ICON_W >= 80.0;
        let rows = if two { 4.0 } else { 8.0 };
        let b = block(ui, rows * row + GROUP_GAP);
        let field_w = if two { col - ICON_W } else { (b.width() - ICON_W).clamp(40.0, 160.0) };
        // The place of the `k`th field (0 to 7, in reading order): its icon's rect and its field's rect.
        let at = |k: usize| {
            let (line, right) = if two { (k / 2, k % 2 == 1) } else { (k, false) };
            let gap = if line >= if two { 2 } else { 4 } { GROUP_GAP } else { 0.0 };
            let (x, y) = (if right { col + 10.0 } else { 0.0 }, line as f32 * row + gap);
            (sub(b, x, y + 1.0, 19.0, 19.0), sub(b, x + ICON_W, y, field_w, FIELD_H))
        };
        let auto = c["leading"]["kind"].as_str() != Some("points");
        let lv = if auto { c["size"].as_f64().map(|s| s * a["para"]["autoLeading"].as_f64().unwrap_or(1.2)) } else { c["leading"]["value"].as_f64() };
        let pct = |key: &str| c[key].as_f64().map(|s| (s * 1000.0).round() / 10.0);
        let names = ["Font Size", "Leading", "Tracking", "Vertical Scale", "Horizontal Scale", "Baseline Shift", "Skew (False Italic)"].map(tr);
        let [size_l, leading_l, tracking_l, vscale_l, hscale_l, baseline_l, skew_l] = &names;
        // Automatic leading shows the value it works out to in parentheses, with the type sizes as its list.
        let fields = [
            (0, "size", "font-size", Number::new(size_l, c["size"].as_f64(), Quantity::Points).range(0.1, 1296.0)),
            (
                1,
                "leading",
                "leading",
                Number::new(leading_l, lv.map(|v| (v * 100.0).round() / 100.0), Quantity::Points)
                    .presets(LEADING_SIZES)
                    .range(0.0, 5000.0)
                    .derived(auto),
            ),
            (
                3,
                "tracking",
                "tracking",
                Number::new(tracking_l, c["tracking"].as_f64(), Quantity::Plain { decimals: 0 }).presets(TRACKING).step(5.0).range(-1000.0, 10000.0),
            ),
            (4, "vScale", "vscale", Number::new(vscale_l, pct("vScale"), Quantity::Percent).presets(SCALES).range(1.0, 1000.0)),
            (5, "hScale", "hscale", Number::new(hscale_l, pct("hScale"), Quantity::Percent).presets(SCALES).range(1.0, 1000.0)),
            (6, "baselineShift", "baseline-shift", Number::new(baseline_l, c["baselineShift"].as_f64(), Quantity::Points).range(-5000.0, 5000.0)),
            (7, "skew", "skew", Number::new(skew_l, c["skew"].as_f64(), Quantity::Degrees).range(-85.0, 85.0)),
        ];
        // Kerning, the one field of its own kind, is drawn in its place among the others, so Tab and assistive
        // technology meet the fields in reading order.
        const KERNING: usize = 2;
        let kerning = |app: &mut DesignApp, ui: &mut Ui| {
            let (icon_at, field_at) = at(KERNING);
            icon_tip(ui, icon_at, "kerning", &tr("Kerning"), true);
            let id = cid(ui, "kerning");
            kerning_field(app, ui, Some(field_at), id, &c["kerning"], target);
        };
        let mut kerning_drawn = false;
        for (k, key, artwork, n) in fields {
            if k > KERNING && !kerning_drawn {
                kerning(app, ui);
                kerning_drawn = true;
            }
            let (icon_at, field_at) = at(k);
            let id = cid(ui, ("char-field", key, key == "leading" && auto));
            let Some(Some(v)) = icon_number(ui, icon_at, field_at, id, artwork, n.edit_target(target)) else { continue };
            let v = match key {
                "leading" => json!({"kind": "points", "value": v}),
                "vScale" | "hScale" => json!(v / 100.0),
                _ => json!(v),
            };
            let _ = app.run("type.char", json!({"attrs": {key: v}}));
        }
        if !kerning_drawn {
            kerning(app, ui);
        }
    }

    /// The options of the underline or strikethrough `key`, under a disclosure titled `title`: weight, offset and
    /// colour.
    fn line_options(app: &mut DesignApp, ui: &mut Ui, c: &Value, key: &str, title: &str) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let open_id = cid(ui, ("line-options-open", key));
        let open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
        let b = block(ui, FIELD_H);
        let id = cid(ui, ("line-options", key));
        let toggled = Disclosure::new(Bind::given(open))
            .id(id)
            .label(title.to_owned())
            .show_at(ui, sub(b, 0.0, 0.0, 20.0, FIELD_H))
            .events
            .committed()
            .copied();
        cell_label(ui, Some(sub(b, 24.0, 0.0, b.width() - 24.0, FIELD_H)), title);
        if let Some(on) = toggled {
            ui.data_mut(|d| d.insert_temp(open_id, on));
        }
        if !open {
            return;
        }
        let size = c["size"].as_f64().unwrap_or(12.0);
        let auto_offset = if key == "underline" { size * 0.12 } else { size * 0.3 };
        let label_w = caption_width(app, ui, &["Weight", "Offset", "Color:"]);
        let row = FIELD_H + 5.0;
        let b = block(ui, 3.0 * row);
        for (k, (name, attr, value)) in [
            ("Weight", format!("{key}Weight"), c[format!("{key}Weight")].as_f64().unwrap_or(size / 14.0)),
            ("Offset", format!("{key}Offset"), c[format!("{key}Offset")].as_f64().unwrap_or(auto_offset)),
        ]
        .into_iter()
        .enumerate()
        {
            let (cap, field) = cells(b, 0.0, k as f32 * row, label_w + 6.0 + 60.0, label_w);
            let label = tr(name);
            cell_label(ui, Some(cap), &label);
            let id = cid(ui, (key, name));
            if let Some(Some(v)) = number_field(ui, Some(field), id, Number::new(&label, Some(value), Quantity::Points)) {
                let v = if name == "Weight" { v.max(0.0) } else { v };
                let _ = app.run("type.char", json!({"attrs": {attr: v}}));
            }
        }
        if let Some(doc) = app.session.active().map(|d| d.doc.clone()) {
            let (cap, field) = cells(b, 0.0, 2.0 * row, label_w + 6.0 + 180.0, label_w);
            cell_label(ui, Some(cap), &tr("Color:"));
            let current = c[format!("{key}Color")].as_str().filter(|s| !s.is_empty()).map(str::to_string);
            let text_color = tr("(Text Color)");
            let id = cid(ui, (key, "color"));
            if let Some(n) =
                swatch_select(ui, Some(field), id, &tr("Color:"), &doc, current.as_deref(), Some(current.as_deref().unwrap_or(&text_color)))
            {
                let _ = app.run("type.char", json!({"attrs": {format!("{key}Color"): n}}));
            }
        }
    }

    /// The Variable Font sliders: one per axis, each with a field for a typed value. A drag previews on the page and is
    /// one undo step once let go; a click, an arrow key or a typed value applies at once.
    fn variable_font_axes(app: &mut DesignApp, ui: &mut egui::Ui, family: &str, style: &str) {
        if family.is_empty() {
            return;
        }
        let db = crate::panels::fonts(app);
        let axes = usable_axes(db.axes(family, style));
        if axes.is_empty() {
            return;
        }
        let base = designcraft_fonts::base_style(style).to_string();
        let face = db.face(family, style);
        let cur = |tag: &str, default: f32| face.coords.iter().find(|(t, _)| t == tag.as_bytes()).map_or(default, |c| c.1);
        let mut values: Vec<(String, f32)> = axes.iter().map(|a| (a.0.clone(), cur(&a.0, a.3))).collect();
        caption(ui, None, crate::i18n::tr(&app.ui.language, "Variable Font"));
        let (mut held, mut dragged, mut applied) = (false, false, false);
        let names: Vec<&str> = axes.iter().map(|a| a.1.as_str()).collect();
        let label_w = caption_width(app, ui, &names);
        let width = full_width(ui);
        for ((tag, name, min, _, max), value) in axes.iter().zip(values.iter_mut()) {
            // Caption, a slider filling the middle, then the value field: every slider is as long.
            let b = block(ui, FIELD_H);
            cell_label(ui, Some(sub(b, 0.0, 0.0, label_w, FIELD_H)), name);
            let slider_w = (width - label_w - PANEL_FIELD_W - 12.0).max(40.0);
            let (step, decimals) = axis_step(*min, *max);
            let id = cid(ui, ("axis", tag));
            let out = Slider::new(Bind::given(f64::from(value.1)), f64::from(*min)..=f64::from(*max))
                .id(id)
                .label(name.clone())
                .step(f64::from(step))
                .show_at(ui, sub(b, label_w + 6.0, 0.0, slider_w, FIELD_H));
            let pressed = out.response.is_pointer_button_down_on() || out.response.dragged();
            held |= pressed;
            for event in out.events {
                match event {
                    EditEvent::Update { value: v, .. } => {
                        value.1 = (v as f32).clamp(*min, *max);
                        dragged = true;
                    }
                    EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => {
                        value.1 = (after as f32).clamp(*min, *max);
                        applied = true;
                    }
                    _ => {}
                }
            }
            let id = cid(ui, ("axis-value", tag));
            let field = sub(b, label_w + 12.0 + slider_w, 0.0, PANEL_FIELD_W, FIELD_H);
            if let Some(Some(v)) = number_field(ui, Some(field), id, Number::new(name, Some(f64::from(value.1)), Quantity::Plain { decimals })) {
                value.1 = (v as f32).clamp(*min, *max);
                applied = true;
            }
        }
        let attrs = json!({"attrs": {"fontStyle": variable_font_style(&base, &values)}});
        if applied {
            app.end_live_preview();
            let _ = app.run("type.char", attrs);
        } else if dragged {
            app.live_preview("Variable Font", "type.char", attrs);
        } else if held {
            app.hold_live_preview();
        }
    }

    pub(super) fn paragraph_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
        let Some(a) = text_attrs(app) else {
            caption(ui, None, crate::i18n::tr(&app.ui.language, "Select text or a text frame."));
            return;
        };
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let u = units(app);
        let p = a["para"].clone();
        let fw = full_width(ui);
        let half = (fw - 10.0) / 2.0;
        let field_w = half - 24.0;
        // Alignment in groups of 3, 4 and 2.
        let cur: Align = serde_json::from_value(p["align"].clone()).unwrap_or_default();
        const GAP: f32 = 8.0;
        let pitch = ((fw - 2.0 * GAP) / 9.0).clamp(16.0, 24.0);
        let b = block(ui, 21.0);
        let mut x = 0.0;
        for (i, (al, artwork)) in PARA_ALIGNS.into_iter().enumerate() {
            if i == 3 || i == 7 {
                x += GAP;
            }
            let (at, id) = (sub(b, x, 0.0, pitch, 21.0), cid(ui, ("align", i)));
            if icon_toggle(ui, at, id, artwork, &tr(al.label()), cur == al) {
                let _ = app.run("type.para", json!({"attrs": {"align": al}}));
            }
            x += pitch;
        }
        // Paragraph Direction, right after alignment, under Show Right-to-Left Features or for a right-to-left
        // paragraph or one with right-to-left text (the panel menu has it either way).
        let rtl = p["direction"] == "rightToLeft";
        if crate::show_rtl_control(app, rtl || a["rightToLeftText"] == true) {
            let b = block(ui, 21.0);
            for (i, (on, dir)) in [(!rtl, "leftToRight"), (rtl, "rightToLeft")].into_iter().enumerate() {
                let (icon, tip) = direction_icon(dir);
                let (at, id) = (sub(b, i as f32 * pitch, 0.0, pitch, 21.0), cid(ui, ("direction", i)));
                if icon_toggle(ui, at, id, icon, &tr(tip), on) && !on {
                    let _ = app.run("type.para", json!({"attrs": {"direction": dir}, "mirrorAlign": true}));
                }
            }
        }
        ui.add_space(6.0);
        // Indents, spacing and drop cap, two to a row as in InDesign.
        let row = FIELD_H + 5.0;
        let b = block(ui, 5.0 * row - 5.0);
        let at = |right: bool, y: f32| {
            let x = if right { half + 10.0 } else { 0.0 };
            (sub(b, x, y + 1.0, 19.0, 19.0), sub(b, x + 24.0, y, field_w, FIELD_H))
        };
        for (i, (l, r)) in PARA_ROWS.into_iter().enumerate() {
            for (right, (artwork, tip, key)) in [(false, l), (true, r)] {
                let (icon_at, field_at) = at(right, i as f32 * row);
                let id = cid(ui, key);
                let label = tr(tip);
                let n = Number::new(&label, p[key].as_f64(), Quantity::Length(u)).range(para_field_min(key), 10_000.0);
                if let Some(Some(v)) = icon_number(ui, icon_at, field_at, id, artwork, n) {
                    let _ = app.run("type.para", json!({"attrs": {key: v}}));
                }
            }
        }
        // Space Between Paragraphs Using Same Style: Ignore (unset) or a space that replaces the space after and before
        // between paragraphs of the same style.
        let ignore = tr("Ignore");
        let label = tr("Space Between Paragraphs Using Same Style");
        let n = Number::new(&label, p["sameParaStyleSpacing"].as_f64(), Quantity::Length(u))
            .presets(SAME_STYLE_SPACING)
            .ignore(&ignore)
            .range(0.0, 10_000.0);
        let (icon_at, field_at) = at(false, 3.0 * row);
        let id = cid(ui, "sameParaStyleSpacing");
        if let Some(v) = icon_number(ui, icon_at, field_at, id, "space-same", n) {
            let _ = app.run("type.para", json!({"attrs": {"sameParaStyleSpacing": v}}));
        }
        for (right, artwork, tip, key, max) in [
            (false, "drop-lines", "Drop Cap Number of Lines", "dropCapLines", designcraft_compose::MAX_DROP_CAP_LINES),
            (true, "drop-chars", "Drop Cap One or More Characters", "dropCapChars", designcraft_compose::MAX_DROP_CAP_CHARS),
        ] {
            let (icon_at, field_at) = at(right, 4.0 * row);
            let id = cid(ui, key);
            let label = tr(tip);
            let n = Number::new(&label, p[key].as_f64(), Quantity::Plain { decimals: 0 }).range(0.0, max as f64);
            if let Some(Some(v)) = icon_number(ui, icon_at, field_at, id, artwork, n) {
                let v = (v.max(0.0) as u64).min(max as u64);
                set_drop_cap(app, ui.ctx(), key, v);
            }
        }
        // Shading and Border: on or off at the left; at the right the Paragraph Borders and Shading dialog on its tab
        // and the colour.
        ui.add_space(10.0);
        let doc = app.session.active().map(|d| d.doc.clone());
        let b = block(ui, 2.0 * row - 5.0);
        for (i, (on_key, color_key, label, artwork, tab, name)) in PARA_DECORATIONS.into_iter().enumerate() {
            let y = i as f32 * row;
            let id = cid(ui, on_key);
            let on = p[on_key].as_bool().unwrap_or(false);
            if let Some(on) = check(ui, Some(sub(b, 0.0, y, half, FIELD_H)), id, &tr(label), on, true) {
                let _ = app.run("type.para", json!({"attrs": {on_key: on}}));
            }
            let id = cid(ui, (on_key, "dialog"));
            if icon_button(ui, sub(b, half + 10.0, y, 23.0, FIELD_H), id, artwork, &tr("Paragraph Borders and Shading…"), false) {
                let _ = app.run("app.paragraphBordersDialog", json!({"tab": tab}));
            }
            if let Some(doc) = &doc {
                let color = p[color_key].as_str().unwrap_or("[Black]").to_string();
                let id = cid(ui, color_key);
                if let Some(sw) =
                    swatch_select(ui, Some(sub(b, half + 34.0, y, half - 24.0, FIELD_H)), id, &tr(name), doc, Some(&color), Some(&color))
                {
                    let _ = app.run("type.para", json!({"attrs": {color_key: sw}}));
                }
            }
        }
        // Hyphenate, and Do Not Align / Align to Baseline Grid.
        ui.add_space(10.0);
        let b = block(ui, FIELD_H);
        let id = cid(ui, "hyphenate");
        if let Some(on) = check(ui, Some(sub(b, 0.0, 0.0, half, FIELD_H)), id, &tr("Hyphenate"), p["hyphenate"].as_bool().unwrap_or(true), true) {
            let _ = app.run("type.para", json!({"attrs": {"hyphenate": on}}));
        }
        let grid = matches!(p["gridAlign"].as_str(), Some("allLines" | "firstLineOnly"));
        for (i, (artwork, tip, on, v)) in GRID_BUTTONS.into_iter().enumerate() {
            let on = on == grid;
            let (at, id) = (sub(b, fw - 48.0 + i as f32 * 25.0, 0.0, 23.0, FIELD_H), cid(ui, ("grid", i)));
            if icon_toggle(ui, at, id, artwork, &tr(tip), on) && !on {
                let _ = app.run("type.para", json!({"attrs": {"gridAlign": v}}));
            }
        }
        ui.add_space(4.0);
        // Kinsoku Set and Mojikumi Set end the panel under Show CJK Features, as InDesign's.
        if crate::cjk_features(app) {
            ui.add_space(6.0);
            crate::panels::properties::text::framework::composition(app, ui, &p, fw, false);
        }
    }
}

/// The Character and Paragraph panels on the framework, driven with real pointer and key events.
#[cfg(test)]
mod framework_tests {
    use super::super::framework_test_kit::*;
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    #[test]
    fn the_character_panels_underline_button_and_size_field_run_type_char_once_each() {
        let mut app = document();
        text_frame(&mut app, "Hello");
        let mut h = open(app, crate::panels::properties::character_panel);
        let steps = undo_steps(&h);
        click(&mut h, Role::Button, "Underline");
        assert_eq!(journal(&h, "type.char").last(), Some(&json!({"attrs": {"underline": true}})));
        assert_eq!(undo_steps(&h), steps + 1);
        assert!(h.query_all_by_label("Underline Options").next().is_some(), "an underline shows its options");
        type_into(&mut h, "Font Size", "18");
        assert_eq!(text_attrs(&mut h)["chars"]["size"].as_f64(), Some(18.0));
        assert_eq!(undo_steps(&h), steps + 2);
    }

    #[test]
    fn the_paragraph_panels_indent_field_and_menu_run_type_para() {
        let mut app = document();
        text_frame(&mut app, "Hello");
        let mut h = open(app, crate::panels::properties::paragraph_panel);
        // Picas: the field reads the app's own spelling.
        type_into(&mut h, "Left Indent", "1p0");
        assert_eq!(text_attrs(&mut h)["para"]["leftIndent"].as_f64(), Some(12.0));
        crate::menus::run_ui(h.state_mut(), super::MENU_COMMAND, &json!({"row": "Balance Ragged Lines"})).unwrap().unwrap();
        assert_eq!(journal(&h, "type.para").last(), Some(&json!({"attrs": {"balanceRagged": true}})));
    }

    #[test]
    fn the_paragraph_panel_menus_direction_rows_mirror_each_paragraphs_alignment() {
        let mut app = document();
        text_frame(&mut app, "Hello");
        let mut h = open(app, crate::panels::properties::paragraph_panel);
        crate::menus::run_ui(h.state_mut(), super::MENU_COMMAND, &json!({"row": "Right to Left"})).unwrap().unwrap();
        assert_eq!(journal(&h, "type.para").last(), Some(&json!({"attrs": {"direction": "rightToLeft"}, "mirrorAlign": true})));
    }

    #[test]
    fn the_paragraph_menus_dialog_rows_refuse_without_text() {
        let mut app = document();
        let menu = super::panel_menu(&mut app);
        let row = menu.iter().flatten().find(|e| e.row == "Hyphenation…").expect("the menu has Hyphenation…");
        assert!(!row.enabled, "Hyphenation… has no text to act on");
        let ran = crate::menus::run_ui(&mut app, super::MENU_COMMAND, &json!({"row": "Hyphenation…"})).expect("a UI command");
        assert!(ran.is_err() && app.ui.dialog.is_none(), "the row is refused: {ran:?}");
        // A dialog the menus offer without text gives back its refusal.
        let ran = crate::menus::run_ui(&mut app, super::MENU_COMMAND, &json!({"row": "Keep Options…"})).expect("a UI command");
        assert!(ran.is_err() && app.ui.dialog.is_none(), "Keep Options… opens nothing without text: {ran:?}");
        // A row the app does not do yet says so; the current direction is only unavailable without text.
        let run = |app: &mut crate::DesignApp, row: &str| {
            crate::menus::run_ui(app, super::MENU_COMMAND, &json!({"row": row})).expect("a UI command").expect_err("refused without text")
        };
        assert!(run(&mut app, "Convert Bullets and Numbering to Text").contains("not supported"));
        assert!(!run(&mut app, "Left to Right").contains("not supported"));
    }

    /// With Show CJK Features the Paragraph panel ends with the kinsoku set and the mojikumi set, and its menu starts
    /// with Hanging Type and Kinsoku Type, each a submenu whose pick sets the paragraph; without, it has none of them.
    #[test]
    fn the_paragraph_panel_has_the_composition_settings_where_cjk_features_show() {
        let mut app = document();
        text_frame(&mut app, "漢字、仮名。");
        app.run("prefs.set", json!({"cjkFeatures": false})).expect("the preference");
        let mut h = open(app, crate::panels::properties::paragraph_panel);
        assert!(!has(&h, Role::ComboBox, "Mojikumi Set"), "Western: no composition rows");
        let menu = super::panel_menu(h.state_mut());
        assert!(menu.iter().flatten().all(|e| e.submenu.is_empty()), "Western: no composition submenus");
        h.state_mut().run("prefs.set", json!({"cjkFeatures": true})).expect("the preference");
        steps(&mut h, 3);
        pick(&mut h, "Mojikumi Set", "Half-Width Line-End Punctuation");
        assert_eq!(text_attrs(&mut h)["para"]["mojikumi"], "LineEndAllOneHalfEmEnum");
        pick(&mut h, "Kinsoku Set", "Hard Kinsoku");
        assert_eq!(text_attrs(&mut h)["para"]["kinsoku"]["name"], "HardKinsoku");
        // The submenus lead the menu, named without the dialogs' colon, and the dock shows each as a submenu row.
        let menu = super::panel_menu(h.state_mut());
        let titles: Vec<&str> = menu[0].iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Hanging Type", "Kinsoku Type"]);
        let rows = super::panel_menu_rows(&menu);
        assert!(matches!(
            &rows[..2],
            [craft_ui_widgets::menu::PanelRow::SubmenuEnabled(_, true, _), craft_ui_widgets::menu::PanelRow::SubmenuEnabled(_, true, _)]
        ));
        for (submenu, entry, key, value) in
            [("Hanging Type:", "Standard", "kinsokuHang", "regular"), ("Kinsoku Type:", "Push Out Only", "kinsokuType", "KinsokuPushOutOnly")]
        {
            let run = |h: &mut Window, params| crate::menus::run_ui(h.state_mut(), super::MENU_COMMAND, &params).expect("a UI command");
            assert!(run(&mut h, json!({"row": submenu})).is_err(), "{submenu} runs nothing itself");
            run(&mut h, json!({"row": submenu, "choice": entry})).expect("the submenu's row runs");
            assert_eq!(text_attrs(&mut h)["para"][key], value, "{submenu} › {entry}");
            let menu = super::panel_menu(h.state_mut());
            let sub = &menu[0].iter().find(|e| e.row == submenu).expect("the submenu").submenu;
            let checked: Vec<&str> = sub.iter().filter(|e| e.checked == Some(true)).map(|e| e.row).collect();
            assert_eq!(checked, [entry], "the picked row is the checked one");
        }
    }

    /// A kinsoku set only a table cell's paragraph has is in the cell's Kinsoku Set menu, so picking it again after
    /// another set gives it back.
    #[test]
    fn a_kinsoku_set_only_a_table_cell_uses_is_in_that_cells_menu() {
        let mut app = document();
        app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).expect("a text frame");
        let table = app.run("table.insert", json!({"rows": 1, "cols": 1})).expect("a table");
        app.run("table.setCell", json!({"row": 0, "col": 0, "text": "漢字、仮名。"})).expect("the cell's text");
        app.run("table.select", json!({"story": table["story"], "table": table["table"], "rows": [0, 0], "cols": [0, 0]})).expect("the cell");
        app.run("type.para", json!({"attrs": {"kinsoku": {"name": "CellRules", "noStart": "、。"}}})).expect("the cell's set");
        app.run("prefs.set", json!({"cjkFeatures": true})).expect("the preference");
        let mut h = open(app, crate::panels::properties::paragraph_panel);
        assert_eq!(text_attrs(&mut h)["para"]["kinsoku"]["name"], "CellRules");
        click(&mut h, Role::ComboBox, "Kinsoku Set");
        assert!(h.query_all_by_label("Hard Kinsoku").next().is_some(), "the built-in sets stay");
        let at = h.query_all_by_label("CellRules").last().expect("the cell's own set is listed").rect().center();
        click_at(&mut h, at);
        assert_eq!(text_attrs(&mut h)["para"]["kinsoku"]["noStart"], "、。", "the set goes by value");
    }

    /// The Kinsoku Set menu follows the document: a set another paragraph gets while the panel is open is listed.
    #[test]
    fn the_kinsoku_set_menu_lists_a_set_the_document_gets_while_the_panel_is_open() {
        let mut app = document();
        let (_, story) = text_frame(&mut app, "漢字、仮名。\n二段落目。");
        app.run("prefs.set", json!({"cjkFeatures": true})).expect("the preference");
        let mut h = open(app, crate::panels::properties::paragraph_panel);
        click(&mut h, Role::ComboBox, "Kinsoku Set");
        assert!(h.query_all_by_label("LateRules").next().is_none(), "not in the document yet");
        h.key_press(egui::Key::Escape);
        steps(&mut h, 2);
        let second = "漢字、仮名。\n".len();
        let app = h.state_mut();
        app.run("text.select", json!({"story": story, "anchor": second, "focus": second})).expect("the second paragraph");
        app.run("type.para", json!({"attrs": {"kinsoku": {"name": "LateRules", "noStart": "。"}}})).expect("its set");
        app.run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).expect("the first paragraph");
        steps(&mut h, 2);
        pick(&mut h, "Kinsoku Set", "LateRules");
        assert_eq!(text_attrs(&mut h)["para"]["kinsoku"]["name"], "LateRules");
    }

    /// A set the document has under a built-in set's name is the set its label picks: the document's rules, not the
    /// built-in ones, reach another paragraph, and a table cell's own rules stay the cell's when its label is picked.
    #[test]
    fn a_built_in_names_label_picks_the_documents_set_of_that_name() {
        let own_rules = |h: &mut Window| text_attrs(h)["para"]["kinsoku"].clone();
        let mut app = document();
        let (_, story) = text_frame(&mut app, "漢字、仮名。\n二段落目。");
        app.run("prefs.set", json!({"cjkFeatures": true})).expect("the preference");
        let second = "漢字、仮名。\n".len();
        app.run("text.select", json!({"story": story, "anchor": second, "focus": second})).expect("the second paragraph");
        app.run("type.para", json!({"attrs": {"kinsoku": {"name": "HardKinsoku", "noStart": "X"}}})).expect("the document's set");
        let documents = app.session.execute("type.selectionAttrs", &json!({})).expect("attrs")["para"]["kinsoku"].clone();
        app.run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).expect("the first paragraph");
        let mut h = open(app, crate::panels::properties::paragraph_panel);
        pick(&mut h, "Kinsoku Set", "Hard Kinsoku");
        assert_eq!(own_rules(&mut h), documents, "the document's rules, not the built-in set's");
        // A cell's set of that name with rules of its own.
        let app = h.state_mut();
        let table = app.run("table.insert", json!({"rows": 1, "cols": 1})).expect("a table");
        app.run("table.setCell", json!({"row": 0, "col": 0, "text": "漢字"})).expect("the cell's text");
        app.run("table.select", json!({"story": table["story"], "table": table["table"], "rows": [0, 0], "cols": [0, 0]})).expect("the cell");
        app.run("type.para", json!({"attrs": {"kinsoku": {"name": "HardKinsoku", "noStart": "Y"}}})).expect("the cell's set");
        steps(&mut h, 2);
        let cells = own_rules(&mut h);
        assert_ne!(cells, documents);
        pick(&mut h, "Kinsoku Set", "Hard Kinsoku");
        assert_eq!(own_rules(&mut h), cells, "the cell keeps its rules");
    }

    /// The captions of the composition rows are shown whole in every interface language: a language whose captions
    /// are longer gets a wider caption column, and each select starts after its caption.
    #[test]
    fn the_composition_captions_fit_their_translations() {
        let cells = |lang: &str| {
            let mut app = document();
            text_frame(&mut app, "Hello");
            app.run("prefs.set", json!({"cjkFeatures": true})).expect("the preference");
            app.ui.language = lang.into();
            let h = open(app, crate::panels::properties::paragraph_panel);
            ["Kinsoku Set:", "Mojikumi Set:"].map(|key| {
                let shown = crate::i18n::tr(lang, key).to_owned();
                let caption = h.query_all_by_label(&shown).next().unwrap_or_else(|| panic!("{lang}: the caption {shown}")).rect();
                let select = h.query_all_by_role_and_label(Role::ComboBox, shown.trim_end_matches(':')).next().expect("its select").rect();
                (caption, select)
            })
        };
        let (english, swedish) = (cells("en"), cells("sv"));
        for ((caption, select), (longer, _)) in english.into_iter().zip(swedish) {
            assert!(select.left() >= caption.right(), "the select starts after its caption: {caption:?} {select:?}");
            assert!(longer.width() > caption.width() + 1.0, "Swedish names these rows at more length: {longer:?} {caption:?}");
        }
        for (caption, select) in swedish {
            assert!(select.left() >= caption.right() && select.width() >= 60.0, "{caption:?} {select:?}");
        }
    }

    #[test]
    fn hyphenate_is_a_framework_check_box_on_the_paragraph_panel() {
        let mut app = document();
        text_frame(&mut app, "Hello");
        let mut h = open(app, crate::panels::properties::paragraph_panel);
        let on = text_attrs(&mut h)["para"]["hyphenate"].as_bool().unwrap_or(true);
        click(&mut h, Role::CheckBox, "Hyphenate");
        assert_eq!(journal(&h, "type.para").last(), Some(&json!({"attrs": {"hyphenate": !on}})));
    }
}
