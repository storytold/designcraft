//! The interface theme: the Craft suite's shared selection, DesignCraft's own record of it, and the one resolved
//! theme that both the framework's widgets and DesignCraft's own drawing take their colours from.
//!
//! What shows, field by field: DesignCraft's own choice (its entry in the suite's selection), else the suite's chosen
//! field, else DesignCraft's record of an earlier choice (a migrated brightness level, or what it showed last), else
//! [`defaults`]. The framework's widgets follow the chosen size and text size ([`Appearance::frame`]); DesignCraft's
//! own drawing stays Compact at the default text size.
//!
//! DesignCraft adjusts a few colours of every theme the same way (selected rows, pasteboard, pressed tools, the
//! ruler): they are computed from the theme's own panel, accent and text, and laid over the theme as `apps.designcraft`
//! pins on a copy of it, which the framework resolves too. High contrast shows the suite's own colours.

use std::sync::{Arc, OnceLock};

use craft_theme::{
    AppDefaults, AppId, ColorToken, ComponentSet, Contrast, ContrastCheck, ContrastChoice, Fallback, Mode, ModeChoice, MotionChoice, Resolved, Rgba,
    Selection, Size, SuiteChoice, SystemAppearance, TextSize, ThemeDef, ThemeId, ThemePair, resolve_selection, resolve_sized,
};
use craft_theme_store::{AppearanceAction, AppearanceDraft, Scope as StoreScope, SelectionChange, Snapshot, SuiteClient, SuiteView};
use craft_ui_shell::shell::SuiteFollow;
use craft_ui_widgets::runtime::frame::{FrameInput, FrameOutput};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::theme::{Brightness, Tokens};

/// The app id whose `apps.<id>` overrides apply: the host's (`framework_host.rs`), so the framework applies the same.
pub const APP_ID: &str = "designcraft";

const PRO: &str = "craft.pro";
const ARTCRAFT: &str = "craft.artcraft";
const PRO_LIGHT_GRAY: &str = "craft.pro-light-gray";

fn app_id() -> Option<AppId> {
    AppId::parse(APP_ID).ok()
}

fn theme_id(id: &str) -> ThemeId {
    ThemeId::parse(id).unwrap_or_else(|_| ThemeId::suite_default())
}

/// What DesignCraft shows for every field nobody chose: ArtCraft in the dark mode (InDesign's Medium Dark), Pro in
/// the light mode, the dark mode, Compact.
pub fn defaults() -> AppDefaults {
    AppDefaults {
        theme: ThemePair { light: theme_id(PRO), dark: theme_id(ARTCRAFT) },
        mode: ModeChoice::Dark,
        size: Size::Compact,
        sizes: Default::default(),
        set: ComponentSet::Creative,
    }
}

/// The suite fields an old brightness level stands for. `None` for Medium Dark: it was everyone's default, so a saved
/// one can't be told from no choice.
fn level_fields(level: Brightness) -> Option<SelectionChange> {
    let dark = |id: &str, contrast| SelectionChange {
        theme_dark: Some(theme_id(id)),
        mode: Some(ModeChoice::Dark),
        contrast: Some(contrast),
        ..SelectionChange::default()
    };
    let light = |id: &str| SelectionChange {
        theme_light: Some(theme_id(id)),
        mode: Some(ModeChoice::Light),
        contrast: Some(ContrastChoice::Standard),
        ..SelectionChange::default()
    };
    match level {
        Brightness::Dark => Some(dark(PRO, ContrastChoice::Standard)),
        Brightness::MediumDark => None,
        Brightness::MediumLight => Some(light(PRO_LIGHT_GRAY)),
        Brightness::Light => Some(light(PRO)),
        Brightness::HighContrast => Some(dark(PRO, ContrastChoice::High)),
    }
}

/// The suite pick `window.brightness` makes for `level`: Medium Dark picks ArtCraft in the dark mode.
pub fn level_pick(level: Brightness) -> SelectionChange {
    level_fields(level).unwrap_or_else(|| SelectionChange {
        theme_dark: Some(theme_id(ARTCRAFT)),
        mode: Some(ModeChoice::Dark),
        contrast: Some(ContrastChoice::Standard),
        ..SelectionChange::default()
    })
}

/// The old level nearest to what shows, which `ui.json` keeps in `brightness` for earlier DesignCraft versions and the
/// level swatches and menu checks read: Medium Dark for a theme that is none of the four.
pub fn nearest_level(theme: &ThemeId, mode: Mode, contrast: Contrast) -> Brightness {
    if contrast == Contrast::High {
        return Brightness::HighContrast;
    }
    match (theme.as_str(), mode) {
        (PRO, Mode::Dark) => Brightness::Dark,
        (PRO_LIGHT_GRAY, _) => Brightness::MediumLight,
        (PRO, Mode::Light) => Brightness::Light,
        _ => Brightness::MediumDark,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// DesignCraft's record, in ui.json (desktop) and local storage (web)

/// DesignCraft's record of the theme choice, kept in its own saved state: what it shows when the suite has no choice
/// for a field (in memory on the web, in a nightly and without saved preferences), and the base the first sync merges
/// with. Values are the suite's names; a value this version doesn't know reads as no choice, so a newer file never
/// fails to load.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ThemeRecord {
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_string")]
    pub theme_light: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_string")]
    pub theme_dark: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_string")]
    pub appearance_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_string")]
    pub contrast: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_string")]
    pub motion: Option<String>,
    /// The old `brightness` has been read into the fields above; it is never read again.
    #[serde(deserialize_with = "lenient_bool")]
    pub theme_migrated: bool,
    /// DesignCraft's own choice, which the suite keeps in its selection: read into the suite once a run, and kept here
    /// only while the suite is in memory (the web, a nightly), which forgets it at quit.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_app_choice")]
    pub app_theme: Option<AppThemeRecord>,
    /// The favourite themes, by id, which the suite keeps for every app: like `app_theme`, here only for a suite in
    /// memory.
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "lenient_strings")]
    pub favorite_themes: Vec<String>,
}

/// DesignCraft's own choice as `ui.json` keeps it; each field may be missing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppThemeRecord {
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_string")]
    pub light: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_string")]
    pub dark: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_string")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_string")]
    pub contrast: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_string")]
    pub motion: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_string")]
    pub size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient_string")]
    pub text_size: Option<String>,
}

impl AppThemeRecord {
    /// DesignCraft's own fields of `own`, its entry in the suite.
    fn of(own: &SuiteChoice) -> Self {
        AppThemeRecord {
            light: own.theme_light.as_ref().map(|id| id.as_str().to_owned()),
            dark: own.theme_dark.as_ref().map(|id| id.as_str().to_owned()),
            mode: choice_name(&own.mode),
            contrast: choice_name(&own.contrast),
            motion: choice_name(&own.motion),
            size: choice_name(&own.size),
            text_size: choice_name(&own.text_size),
        }
    }
}

fn lenient_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Value::deserialize(d)?.as_str().map(str::to_owned))
}

fn lenient_strings<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Value::deserialize(d)?.as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default())
}

fn lenient_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Value::deserialize(d)?.as_bool().unwrap_or(false))
}

fn lenient_app_choice<'de, D: Deserializer<'de>>(d: D) -> Result<Option<AppThemeRecord>, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(d)?).ok())
}

/// A suite enum value from its name, as `selection.json` writes it.
fn parse_choice<T: serde::de::DeserializeOwned>(s: &Option<String>) -> Option<T> {
    s.as_ref().and_then(|s| serde_json::from_value(Value::String(s.clone())).ok())
}

/// A suite enum value's name, as `selection.json` writes it.
fn name<T: Serialize>(value: &T) -> Option<String> {
    serde_json::to_value(value).ok().and_then(|v| v.as_str().map(str::to_owned))
}

/// A mode choice by its name: light, dark or system.
fn parse_mode(mode: &str) -> Result<ModeChoice, String> {
    parse_choice(&Some(mode.to_owned())).ok_or_else(|| format!("unknown mode `{mode}`: use light, dark or system"))
}

fn choice_name<T: Serialize>(value: &Option<T>) -> Option<String> {
    value.as_ref().and_then(|v| serde_json::to_value(v).ok()).and_then(|v| v.as_str().map(str::to_owned))
}

impl ThemeRecord {
    /// The fields as a suite choice; unknown values are no choice. Size and text size are not DesignCraft's to keep.
    pub fn choice(&self) -> SuiteChoice {
        let id = |s: &Option<String>| s.as_deref().and_then(|s| ThemeId::parse(s).ok());
        SuiteChoice {
            theme_light: id(&self.theme_light),
            theme_dark: id(&self.theme_dark),
            mode: parse_choice(&self.appearance_mode),
            contrast: parse_choice(&self.contrast),
            motion: parse_choice(&self.motion),
            ..SuiteChoice::default()
        }
    }

    /// Records `choice`'s theme, mode, contrast and motion, keeping the migration mark and DesignCraft's own choice.
    fn record(&mut self, choice: &SuiteChoice) {
        self.theme_light = choice.theme_light.as_ref().map(|id| id.as_str().to_owned());
        self.theme_dark = choice.theme_dark.as_ref().map(|id| id.as_str().to_owned());
        self.appearance_mode = choice_name(&choice.mode);
        self.contrast = choice_name(&choice.contrast);
        self.motion = choice_name(&choice.motion);
    }

    /// Reads an old `brightness` once: a level other than Medium Dark becomes the fields it stands for. Nothing goes to
    /// the suite; the fields fill only what the suite hasn't chosen.
    pub fn migrate(&mut self, level: Brightness) {
        if self.theme_migrated {
            return;
        }
        if let Some(fields) = level_fields(level) {
            self.record(&fields.applied_to(&self.choice()));
        }
        self.theme_migrated = true;
    }

    /// DesignCraft's own choice as a change of its entry in the suite; unknown values are no choice.
    fn own_change(&self) -> SelectionChange {
        let Some(own) = self.app_theme.as_ref() else { return SelectionChange::default() };
        let id = |s: &Option<String>| s.as_deref().and_then(|s| ThemeId::parse(s).ok());
        SelectionChange {
            theme_light: id(&own.light),
            theme_dark: id(&own.dark),
            mode: parse_choice(&own.mode),
            contrast: parse_choice(&own.contrast),
            motion: parse_choice(&own.motion),
            size: parse_choice(&own.size),
            text_size: parse_choice(&own.text_size),
        }
    }
}

/// `chosen`'s fields, else `record`'s.
fn merged(chosen: &SuiteChoice, record: &SuiteChoice) -> SuiteChoice {
    SuiteChoice {
        theme_light: chosen.theme_light.clone().or_else(|| record.theme_light.clone()),
        theme_dark: chosen.theme_dark.clone().or_else(|| record.theme_dark.clone()),
        mode: chosen.mode.or(record.mode),
        contrast: chosen.contrast.or(record.contrast),
        motion: chosen.motion.or(record.motion),
        size: chosen.size.or(record.size),
        text_size: chosen.text_size.or(record.text_size),
    }
}

/// What DesignCraft resolves for `choice`: the defaults fill the rest, then size and text size are fixed.
fn selection(choice: &SuiteChoice) -> Selection {
    let mut sel = choice.with_defaults(&defaults());
    sel.size = Size::Compact;
    sel.text_size = TextSize::default();
    sel
}

// ---------------------------------------------------------------------------------------------------------------
// The resolved look

/// One theme as DesignCraft shows it.
#[derive(Clone, Debug)]
pub struct Look {
    /// The theme shown (the selection's, a default, or the suite default when neither is known).
    pub theme: ThemeId,
    /// Its display name.
    pub name: String,
    /// The theme with DesignCraft's rules as `apps.designcraft` pins: what the framework resolves too. `None` when no
    /// theme was found, not even a built-in: the framework shows its own default.
    pub def: Option<Arc<ThemeDef>>,
    /// The variant shown.
    pub mode: Mode,
    pub contrast: Contrast,
    pub reduced_motion: bool,
    /// DesignCraft's interface colours.
    pub tokens: Tokens,
    /// The resolved suite tokens, the same values the framework draws with.
    pub resolved: Arc<Resolved>,
    /// Why the theme or mode shown differs from the selection.
    pub notices: Vec<Fallback>,
}

impl Look {
    /// The old level nearest to this look.
    pub fn level(&self) -> Brightness {
        nearest_level(&self.theme, self.mode, self.contrast)
    }

    /// Contrast pairs that fail with DesignCraft's rule colours and not without them.
    pub fn rule_warnings(&self, without: &Resolved) -> Vec<ContrastCheck> {
        self.resolved.warnings.iter().filter(|w| !without.warnings.contains(w)).cloned().collect()
    }
}

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let [ar, ag, ab, aa] = a.0;
    let [br, bg, bb, _] = b.0;
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Rgba([m(ar, br), m(ag, bg), m(ab, bb), aa])
}

const BLACK: Rgba = Rgba([0, 0, 0, 255]);
const WHITE: Rgba = Rgba([255, 255, 255, 255]);

/// DesignCraft's rule colours from a resolve without them: selected rows, pasteboard, pressed and active-tool fills,
/// and the ruler, each from the theme's panel `P`, accent `A` and text `T`.
struct Rules {
    selected: Rgba,
    canvas: Rgba,
    pressed: Rgba,
    ruler: Rgba,
}

impl Rules {
    fn of(r: &Resolved) -> Rules {
        let c = &r.tokens;
        let (p, a, t) = (c.color(ColorToken::SurfacePanel), c.color(ColorToken::AccentIndicator), c.color(ColorToken::TextNormal));
        if r.variant_used == Mode::Dark {
            Rules { selected: mix(p, a, 0.35), canvas: mix(p, t, 0.06), pressed: mix(p, BLACK, 0.42), ruler: mix(p, BLACK, 0.6) }
        } else {
            Rules { selected: mix(p, a, 0.28), canvas: mix(p, BLACK, 0.12), pressed: mix(p, BLACK, 0.16), ruler: mix(p, WHITE, 0.2) }
        }
    }

    /// `def` with these colours as DesignCraft's pins in `mode`, over any `apps.designcraft` pins it has.
    fn pinned(&self, def: &ThemeDef, mode: Mode, app: &AppId) -> ThemeDef {
        let mut def = def.clone();
        let app = def.apps.entry(app.clone()).or_default();
        let pins = match mode {
            Mode::Light => &mut app.pins.light,
            Mode::Dark => &mut app.pins.dark,
        };
        for (token, color) in [
            (ColorToken::StateSelected, self.selected),
            (ColorToken::SurfaceCanvas, self.canvas),
            (ColorToken::StatePressed, self.pressed),
            (ColorToken::AccentSoft, self.pressed),
        ] {
            // A reference in the same layer would win over the colour.
            pins.refs.remove(&token);
            pins.colors.insert(token, color);
        }
        def
    }
}

/// Resolves `sel` for DesignCraft with its rules, looking themes up in `lookup` (built-ins and the suite's library).
pub fn resolve_look(sel: &Selection, system: SystemAppearance, lookup: &mut dyn FnMut(&ThemeId) -> Option<ThemeDef>) -> Look {
    let defaults = defaults();
    let app = app_id();
    let mut found: Option<ThemeDef> = None;
    let shown = resolve_selection(sel, system, Mode::Dark, &defaults, app.as_ref(), &mut |id| {
        let def = lookup(id);
        found.clone_from(&def);
        def
    });
    let def = found
        .filter(|def| def.id == shown.theme)
        .or_else(|| craft_theme::builtins().iter().find(|t| t.id == shown.theme).cloned())
        .or_else(|| craft_theme::builtins().first().cloned());
    let appearance = shown.appearance;
    let mode = shown.resolved.variant_used;
    let (def, resolved, ruler) = match (&app, def) {
        (Some(app), Some(def)) if appearance.contrast == Contrast::Standard => {
            let rules = Rules::of(&shown.resolved);
            let def = rules.pinned(&def, mode, app);
            let resolved = resolve_sized(&def, appearance, Some(app), &defaults.sizes);
            (Some(def), resolved, rules.ruler)
        }
        // High contrast: the suite's own colours, and the ruler as the chrome.
        (_, def) => {
            let chrome = shown.resolved.tokens.color(ColorToken::SurfaceChrome);
            (def, shown.resolved, chrome)
        }
    };
    let tokens = Tokens::from_resolved(&resolved.tokens, mode, appearance.contrast, ruler);
    let name = def.as_ref().map_or_else(|| shown.theme.as_str().to_owned(), |def| def.name.clone());
    Look {
        theme: shown.theme,
        name,
        def: def.map(Arc::new),
        mode,
        contrast: appearance.contrast,
        reduced_motion: appearance.reduced_motion,
        tokens,
        resolved: Arc::new(resolved),
        notices: shown.notices,
    }
}

/// The colours of the theme choice a browser kept (`json`, the stored [`ThemeRecord`]) when the OS prefers dark colours (`system_dark`): for
/// the page's own panels, which show before or without the egui window. A missing or unreadable choice gives the
/// default; a library theme, which a browser doesn't load, gives the built-in the suite falls back to.
pub fn tokens_of_stored(json: Option<&str>, system_dark: bool) -> Tokens {
    let record: ThemeRecord = json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    let sel = selection(&record.choice());
    let system = SystemAppearance { mode: Some(if system_dark { Mode::Dark } else { Mode::Light }), ..SystemAppearance::default() };
    resolve_look(&sel, system, &mut |id| craft_theme::builtins().iter().find(|t| t.id == *id).cloned()).tokens
}

/// The look of an old brightness level on the built-in themes: the level swatches, and kits and tests that pick a
/// level.
pub fn level_look(level: Brightness) -> &'static Look {
    static LOOKS: OnceLock<Vec<Look>> = OnceLock::new();
    let looks = LOOKS.get_or_init(|| {
        Brightness::ALL
            .iter()
            .map(|&b| {
                let sel = selection(&level_pick(b).applied_to(&SuiteChoice::default()));
                resolve_look(&sel, SystemAppearance::default(), &mut |id| craft_theme::builtins().iter().find(|t| t.id == *id).cloned())
            })
            .collect()
    });
    let at = Brightness::ALL.iter().position(|&b| b == level).unwrap_or(0);
    &looks[at]
}

// ---------------------------------------------------------------------------------------------------------------
// The suite

/// DesignCraft's app id, its entry in the suite's selection: the suite's own list of its apps names it, parsed.
pub fn designcraft() -> AppId {
    let mut apps = craft_theme::suite_apps().into_iter().map(|(id, _)| id);
    let listed = apps.find(|id| id.as_str() == APP_ID);
    // The list always names DesignCraft (a test checks it); the parse is the fallback should it not.
    listed.or_else(app_id).unwrap_or_else(|| craft_theme::suite_apps().swap_remove(0).0)
}

/// The suite's selection as DesignCraft follows it, and the look it shows now.
pub struct Appearance {
    /// The suite: its client, the Import and Remove steps of the Appearance group, and `.crafttheme` drops.
    follow: SuiteFollow,
    app: AppId,
    look: Arc<Look>,
    /// What `look` was resolved from; `None` resolves at the next sync.
    resolved_for: Option<(Selection, SystemAppearance)>,
    /// The snapshot `look` was resolved from: a library theme can change under the same selection.
    snapshot: Option<Arc<Snapshot>>,
    /// The OS's appearance at the last sync.
    system: SystemAppearance,
    /// What Preferences' Appearance group holds before OK: shown at once, written at OK, dropped by Cancel.
    draft: Option<AppearanceDraft>,
    /// DesignCraft's own choice and favourites from `ui.json` have gone to the suite this run.
    carried: bool,
    /// DesignCraft held a choice of its own at the last sync.
    had_own: bool,
    /// The group changed the draft: the next look it brings is not announced (the group says it itself).
    quiet: bool,
    /// The theme, variant and contrast last shown, to tell when one changes.
    announced: Option<(ThemeId, Mode, Contrast)>,
    /// What to say to assistive technology: the look changed away from the group (the theme's name and variant).
    announcement: Option<(String, Mode)>,
}

impl Default for Appearance {
    fn default() -> Self {
        Self::memory()
    }
}

impl Appearance {
    /// An in-memory suite: the web, a nightly, a run without saved preferences, and tests.
    pub fn memory() -> Self {
        Self::with_client(SuiteClient::memory())
    }

    fn with_client(client: SuiteClient) -> Self {
        let app = designcraft();
        Appearance {
            follow: SuiteFollow::new(client, app.clone(), defaults()),
            app,
            look: Arc::new(level_look(Brightness::default()).clone()),
            resolved_for: None,
            snapshot: None,
            system: SystemAppearance::default(),
            draft: None,
            carried: false,
            had_own: false,
            quiet: false,
            announced: None,
            announcement: None,
        }
    }

    /// Opens the suite folder this machine shares with the other Craft apps. A nightly and a portable install stay
    /// in memory, apart from the installed apps' choice; so does a run with `CRAFT_SUITE_DIR` set empty.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(ctx: &egui::Context) -> Self {
        use craft_theme_store::{StoreOptions, SuiteDir, SuiteWatch};
        let ctx = ctx.clone();
        let options = StoreOptions::new(concat!("designcraft ", env!("CARGO_PKG_VERSION")));
        let dir = SuiteDir::resolve(crate::channel::is_nightly() || designcraft_engine::profile::is_portable());
        Self::with_client(SuiteClient::new(SuiteWatch::open(&dir, options, move || ctx.request_repaint())))
    }

    /// The look on screen.
    pub fn look(&self) -> &Arc<Look> {
        &self.look
    }

    /// The suite client (the Appearance group and tests read it).
    pub fn client(&self) -> &SuiteClient {
        self.follow.client()
    }

    /// The suite client, to make changes as another app would (tests) or answer a conflict.
    pub fn client_mut(&mut self) -> &mut SuiteClient {
        self.follow.client_mut()
    }

    /// The frame's suite work, before the pass: the Import and Remove steps go on (their questions on the main
    /// window, the file picker through `input`'s host), `.crafttheme` drops are claimed, and the framework's widgets
    /// take the chosen size and text size. The theme, mode, contrast and motion at the root stay DesignCraft's, which
    /// [`sync`](Self::sync) resolves with its rules.
    pub fn frame(&mut self, ctx: &egui::Context, input: &mut FrameInput) {
        let root = &mut input.root;
        let kept = (root.mode, root.contrast, root.motion);
        self.follow.frame(ctx, input);
        let root = &mut input.root;
        (root.mode, root.contrast, root.motion) = kept;
        match &self.look.def {
            Some(def) => root.set_library_theme(Arc::clone(def)),
            None => root.set_theme(self.look.theme.clone()),
        }
    }

    /// Takes the `.crafttheme` files dropped on a window from the last frame's `output`, to install them.
    pub fn take_dropped(&mut self, output: &mut FrameOutput) {
        self.follow.take_dropped(output);
    }

    /// Hands the suite DesignCraft's own choice and favourites from `ui.json`, once a run, when the suite has been
    /// read. A suite on disk keeps them from then on, so the record lets them go; a suite in memory forgets them at
    /// quit, so the record keeps them for the next start.
    fn carry_own(&mut self, record: &mut ThemeRecord) {
        if self.carried || !self.client().selection_read() {
            return;
        }
        self.carried = true;
        let own = record.own_change();
        if !own.is_empty() {
            self.follow.choose(own);
        }
        for id in record.favorite_themes.iter().filter_map(|id| ThemeId::parse(id).ok()) {
            self.client_mut().favorite(id, true);
        }
    }

    /// Brings the record's copy of DesignCraft's own choice and favourites up to the suite's. A suite on disk keeps
    /// them, so the record lets each go once the suite has stored it (a failed write leaves it for the next start);
    /// one in memory forgets them at quit, so the record copies the suite's.
    fn keep_own(&self, record: &mut ThemeRecord) {
        if !self.carried {
            return;
        }
        let client = self.client();
        if client.library_folder().is_some() {
            let stored = client.accepted().entry(&StoreScope::App(self.app.clone()));
            if record.own_change().applied_to(&stored) == stored {
                record.app_theme = None;
            }
            let favorites = &client.accepted().favorites;
            record.favorite_themes.retain(|id| ThemeId::parse(id).is_ok_and(|id| !favorites.contains(&id)));
            return;
        }
        let own = client.app_view(&self.app).own;
        record.app_theme = (own != SuiteChoice::default()).then(|| AppThemeRecord::of(&own));
        record.favorite_themes = client.accepted().favorites.iter().map(|id| id.as_str().to_owned()).collect();
    }

    /// Takes the suite's news and brings `record` up to what shows: DesignCraft's own choice over the suite's chosen
    /// fields, else the record's. Resolves again when the selection, the OS's appearance or the suite's themes
    /// changed. Returns whether the look changed.
    pub fn sync(&mut self, record: &mut ThemeRecord, system: SystemAppearance) -> bool {
        self.system = system;
        self.carry_own(record);
        self.follow.sync();
        // Until the suite's selection is read, nobody's choice is known: the record shows.
        let read = self.client().selection_read();
        let chosen = if read { self.client().shown(&StoreScope::App(self.app.clone())) } else { SuiteChoice::default() };
        // DesignCraft's own choice cleared since the last sync (here or by another app): what it showed of its own is
        // no fallback either.
        let own = read && self.own_on();
        if self.had_own && !own {
            record.record(&self.client().shown(&StoreScope::Suite));
        }
        self.had_own = own;
        let choice = merged(&chosen, &record.choice());
        if choice != record.choice() {
            record.record(&choice);
        }
        // From here on the record holds the choice; an old `brightness` is never read into it again.
        record.theme_migrated = true;
        // The group's draft shows over the choice without being written anywhere; the follow knows it, so an import
        // lands in it and a theme it picks counts as in use.
        self.follow.preview(self.draft.as_ref());
        let sel = match &self.draft {
            Some(draft) => {
                // Use the Same as All Apps previews as OK will show it: without DesignCraft's own fields as fallback.
                let mut fallback = record.clone();
                if draft.same_as_all_apps {
                    fallback.record(&self.client().shown(&StoreScope::Suite));
                }
                selection(&merged(&self.client().shown_with(&self.app, draft), &fallback.choice()))
            }
            None => selection(&choice),
        };
        let snapshot = Arc::clone(self.client().snapshot());
        let key = (sel, system);
        let same_snapshot = self.snapshot.as_ref().is_some_and(|seen| Arc::ptr_eq(seen, &snapshot));
        if same_snapshot && self.resolved_for.as_ref() == Some(&key) {
            self.quiet = false;
            return false;
        }
        self.keep_own(record);
        let client = self.client();
        // A draft may pick any library theme, loaded for the apps or not.
        let look = if self.draft.is_some() {
            resolve_look(&key.0, system, &mut |id| client.preview(id))
        } else {
            resolve_look(&key.0, system, &mut |id| client.theme(id))
        };
        self.resolved_for = Some(key);
        self.snapshot = Some(snapshot);
        let changed = look.tokens != self.look.tokens || look.def != self.look.def || look.reduced_motion != self.look.reduced_motion;
        let shown = (look.theme.clone(), look.mode, look.contrast);
        if self.announced.as_ref() != Some(&shown) {
            // The first look at start-up and a change made in the group are not news.
            if self.announced.is_some() && !self.quiet {
                self.announcement = Some((look.name.clone(), look.mode));
            }
            self.announced = Some(shown);
        }
        self.quiet = false;
        self.look = Arc::new(look);
        changed
    }

    // -- The Appearance group's draft -------------------------------------------------------------------------------

    /// Whether Preferences holds a draft.
    pub fn has_draft(&self) -> bool {
        self.draft.is_some()
    }

    /// The draft the Appearance group edits, empty when Preferences has none yet. A theme an import installed while
    /// the group shows is picked in it.
    pub fn draft_mut(&mut self) -> &mut AppearanceDraft {
        let imported = self.follow.take_imported().and_then(|id| self.client().preview(&id));
        let draft = self.draft.get_or_insert_with(AppearanceDraft::default);
        if let Some(def) = imported {
            draft.change = std::mem::take(&mut draft.change).then(SelectionChange::pick_theme(&def));
        }
        draft
    }

    /// What the Appearance group shows: the suite's choice, DesignCraft's own, the library, and what DesignCraft
    /// shows, every field filled (`record`'s earlier choice, else DesignCraft's defaults), so the rows show it.
    pub fn view(&self, record: &ThemeRecord) -> SuiteView {
        let mut view = self.follow.view();
        let full = merged(&view.shown, &record.choice()).with_defaults(&defaults());
        view.shown = SuiteChoice {
            theme_light: Some(full.theme.light),
            theme_dark: Some(full.theme.dark),
            mode: Some(full.mode),
            contrast: Some(full.contrast),
            motion: Some(full.motion),
            size: Some(full.size),
            text_size: Some(full.text_size),
        };
        view
    }

    /// The group changed the draft this pass: the look it brings is not announced.
    pub fn draft_changed(&mut self) {
        self.quiet = true;
    }

    /// Runs what the Appearance group asked for outside the draft: Import Theme…, Remove… or a favourite.
    pub fn run(&mut self, action: AppearanceAction) {
        self.follow.run(action);
    }

    /// OK: the draft goes to the suite in one commit (DesignCraft's own choice, or All Apps).
    pub fn commit_draft(&mut self, record: &mut ThemeRecord) {
        let Some(mut draft) = self.draft.take() else { return };
        // A theme installed while Preferences showed another section is picked, as it would be on this one.
        if let Some(def) = self.follow.take_imported().and_then(|id| self.client().preview(&id)) {
            draft.change = std::mem::take(&mut draft.change).then(SelectionChange::pick_theme(&def));
        }
        if draft.same_as_all_apps {
            // DesignCraft follows the suite again: what it showed of its own is no fallback either.
            record.record(&self.client().shown(&StoreScope::Suite));
        }
        // Nothing asked: no write, which would also clear other apps' notices.
        if draft != AppearanceDraft::default() {
            self.follow.commit(draft);
        } else {
            self.follow.preview(None);
        }
        self.quiet = true;
        self.sync(record, self.system);
    }

    /// Cancel: the draft is dropped and the look goes back to the saved choice.
    pub fn drop_draft(&mut self) {
        // A theme installed meanwhile stays installed, unused.
        self.follow.take_imported();
        if self.draft.take().is_some() {
            self.follow.preview(None);
            self.quiet = true;
        }
    }

    /// Whether DesignCraft holds a choice of its own in any field, over the suite's.
    pub fn own_on(&self) -> bool {
        self.own() != SuiteChoice::default()
    }

    /// DesignCraft's own fields, changes on their way included.
    pub fn own(&self) -> SuiteChoice {
        self.client().app_view(&self.app).own
    }

    /// What the look change away from the group says, once: the theme's name and the variant shown ("Theme: ArtCraft,
    /// Dark" once translated).
    pub fn take_announcement(&mut self) -> Option<(String, Mode)> {
        self.announcement.take()
    }

    /// A pick made in DesignCraft for the suite or for DesignCraft alone: it goes to the suite, and to the record,
    /// and shows at once. Returns whether the look changed.
    pub fn pick(&mut self, change: SelectionChange, scope: Scope, record: &mut ThemeRecord) -> bool {
        // A pick from a command or the menu while Preferences holds a draft wins over the draft's unsaved pick of the
        // same fields, so it shows; the draft keeps its other changes.
        if let Some(draft) = self.draft.as_mut() {
            let unsaved = &mut draft.change;
            if change.theme_light.is_some() {
                unsaved.theme_light = None;
            }
            if change.theme_dark.is_some() {
                unsaved.theme_dark = None;
            }
            if change.mode.is_some() {
                unsaved.mode = None;
            }
            if change.contrast.is_some() {
                unsaved.contrast = None;
            }
            if change.motion.is_some() {
                unsaved.motion = None;
            }
        }
        record.record(&change.applied_to(&record.choice()));
        match scope {
            Scope::Suite => self.client_mut().change(StoreScope::Suite, change),
            Scope::App => self.follow.choose(change),
        }
        self.sync(record, self.system)
    }

    /// `window.brightness`: an old level's theme, mode and contrast for the suite or for DesignCraft alone.
    pub fn pick_level(&mut self, level: Brightness, scope: Scope, record: &mut ThemeRecord) {
        self.pick(level_pick(level), scope, record);
    }

    /// Whether the contrast chosen (with Preferences' draft) is high, not standard or the OS's.
    pub fn high_contrast_chosen(&self) -> bool {
        self.selection().is_some_and(|sel| sel.contrast == ContrastChoice::High)
    }

    /// The selection shown now, DesignCraft's own choice over the suite's (`None` before the first sync).
    pub fn selection(&self) -> Option<&Selection> {
        self.resolved_for.as_ref().map(|(sel, _)| sel)
    }

    /// Theme `id` as the suite knows it: a built-in or a library theme, loaded or not. An error names it and why it
    /// can't be picked.
    fn known_theme(&self, id: &str) -> Result<ThemeDef, String> {
        let parsed = ThemeId::parse(id).map_err(|_| format!("`{id}` is not a theme id"))?;
        if let Some(def) = self.client().preview(&parsed) {
            return Ok(def);
        }
        let problem = self.client().problems().iter().find_map(|p| match p {
            craft_theme_store::Problem::File { kind: craft_theme_store::FileKind::Theme, stem, error } if stem == id => Some(error.to_string()),
            _ => None,
        });
        Err(match problem {
            Some(why) => format!("theme `{id}` can't be loaded: {why}"),
            None => format!("unknown theme `{id}`"),
        })
    }

    /// `window.theme`: puts theme `theme` in `slot` (both slots for a theme with both variants, else its own) for the
    /// suite or for DesignCraft alone, and sets `mode` in the same pick (an Appearance menu row: the theme in one
    /// slot, shown in that mode). Without `slot` or `mode`, a single-variant theme also sets the mode to its variant
    /// when the other variant shows, so the pick shows. `theme: None` with [`Scope::App`] clears DesignCraft's own
    /// choice: it follows the suite in every field.
    pub fn set_theme(
        &mut self,
        theme: Option<&str>,
        slot: Option<&str>,
        mode: Option<&str>,
        scope: Scope,
        record: &mut ThemeRecord,
    ) -> Result<(), String> {
        let Some(theme) = theme else {
            return match scope {
                Scope::App => {
                    // Preferences' unsaved edits for DesignCraft would bring the choice back at OK.
                    if let Some(draft) = self.draft.as_mut().filter(|draft| draft.target == craft_theme_store::Target::ThisApp) {
                        draft.change = SelectionChange::default();
                    }
                    let app = self.app.clone();
                    self.client_mut().follow_suite(app);
                    record.record(&self.client().shown(&StoreScope::Suite));
                    self.sync(record, self.system);
                    Ok(())
                }
                Scope::Suite => Err("a theme is needed; `theme: null` clears DesignCraft's own choice with `scope: \"app\"`".to_owned()),
            };
        };
        let given_mode = mode.map(parse_mode).transpose()?;
        let def = self.known_theme(theme)?;
        let has = |mode: Mode| def.variants.mode_for(mode) == mode;
        let (light, dark) = match slot {
            None => (has(Mode::Light), has(Mode::Dark)),
            Some("light") => (true, false),
            Some("dark") => (false, true),
            Some("both") => (true, true),
            Some(other) => return Err(format!("unknown slot `{other}`: use light, dark or both")),
        };
        for (wanted, mode, name) in [(light, Mode::Light, "light"), (dark, Mode::Dark, "dark")] {
            if wanted && !has(mode) {
                return Err(format!("theme `{theme}` has no {name} variant"));
            }
        }
        // Decided from what shows now, so the look is brought up to date first.
        self.sync(record, self.system);
        let variant = if light { Mode::Light } else { Mode::Dark };
        let mode = given_mode.or_else(|| (slot.is_none() && light != dark && self.look.mode != variant).then(|| ModeChoice::from(variant)));
        let change = SelectionChange { mode, ..SelectionChange::use_modes(def.id.clone(), light, dark) };
        self.pick(change, scope, record);
        Ok(())
    }

    /// `window.appearanceMode`: the mode for the suite or for DesignCraft alone; `next` is the other of light and dark
    /// from the mode shown (the Appearance menu's toggle row).
    pub fn set_mode(&mut self, mode: &str, scope: Scope, record: &mut ThemeRecord) -> Result<(), String> {
        let choice = if mode == "next" {
            // Decided from what shows now, so the look is brought up to date first.
            self.sync(record, self.system);
            ModeChoice::from(if self.look.mode == Mode::Dark { Mode::Light } else { Mode::Dark })
        } else {
            parse_mode(mode)?
        };
        self.pick(SelectionChange::mode(choice), scope, record);
        Ok(())
    }

    /// `window.contrast`: the contrast for the suite or for DesignCraft alone; `toggle` is high, or standard while
    /// high is chosen.
    pub fn set_contrast(&mut self, contrast: &str, scope: Scope, record: &mut ThemeRecord) -> Result<(), String> {
        let choice: ContrastChoice = if contrast == "toggle" {
            self.sync(record, self.system);
            if self.high_contrast_chosen() { ContrastChoice::Standard } else { ContrastChoice::High }
        } else {
            parse_choice(&Some(contrast.to_owned())).ok_or_else(|| format!("unknown contrast `{contrast}`: use standard, high, system or toggle"))?
        };
        self.pick(SelectionChange::contrast(choice), scope, record);
        Ok(())
    }

    /// `window.motion`: the motion for the suite or for DesignCraft alone.
    pub fn set_motion(&mut self, motion: &str, scope: Scope, record: &mut ThemeRecord) -> Result<(), String> {
        let choice = match motion {
            "full" => MotionChoice::Full,
            "reduced" => MotionChoice::Reduced,
            "system" => MotionChoice::System,
            _ => return Err(format!("unknown motion `{motion}`: use full, reduced or system")),
        };
        self.pick(SelectionChange::motion(choice), scope, record);
        Ok(())
    }

    /// `window.appearanceApplyMine`: sends the change another app's choice blocked again, as Preferences' Apply Mine
    /// does.
    pub fn apply_mine(&mut self, record: &mut ThemeRecord) -> Result<(), String> {
        let Some((_, _, mine)) = self.client().conflict().cloned() else {
            return Err("no theme change of yours was blocked by another Craft app: nothing to apply".to_owned());
        };
        record.record(&mine.applied_to(&record.choice()));
        self.client_mut().apply_mine();
        self.sync(record, self.system);
        Ok(())
    }

    /// `window.appearance`: the suite's choice, DesignCraft's own, which applies, what shows, and the themes to pick.
    pub fn report(&self) -> Value {
        let client = self.client();
        // The suite's own choice (nothing written to it yet reads as the defaults), not the record DesignCraft follows.
        let suite = if client.selection_read() { client.shown(&StoreScope::Suite) } else { SuiteChoice::default() }.with_defaults(&defaults());
        let own = client.app_view(&self.app).own;
        let has_own = own != SuiteChoice::default();
        let look = &self.look;
        let notices: Vec<Value> = look
            .notices
            .iter()
            .map(|n| match n {
                Fallback::UnknownTheme(id) => serde_json::json!({"kind": "unknownTheme", "theme": id.as_str()}),
                Fallback::OnlyVariant(mode) => serde_json::json!({"kind": "onlyVariant", "mode": name(&ModeChoice::from(*mode))}),
                Fallback::SystemSilent => serde_json::json!({"kind": "systemSilent"}),
            })
            .collect();
        let variants = |def: &ThemeDef| -> Vec<&str> {
            [(Mode::Light, "light"), (Mode::Dark, "dark")].into_iter().filter(|(m, _)| def.variants.mode_for(*m) == *m).map(|(_, n)| n).collect()
        };
        let mut themes: Vec<Value> = craft_theme::builtins()
            .iter()
            .map(|def| serde_json::json!({"id": def.id.as_str(), "name": def.name, "variants": variants(def), "source": "builtin"}))
            .collect();
        themes.extend(
            client.snapshot().index.iter().map(
                |entry| serde_json::json!({"id": entry.id.as_str(), "name": entry.name, "variants": variants(&entry.theme), "source": "library"}),
            ),
        );
        let id = |id: &Option<ThemeId>| id.as_ref().map(|id| id.as_str().to_owned());
        serde_json::json!({
            "suite": {
                "themeLight": suite.theme.light.as_str(),
                "themeDark": suite.theme.dark.as_str(),
                "mode": name(&suite.mode),
                "contrast": name(&suite.contrast),
                "motion": name(&suite.motion),
            },
            "app": has_own.then(|| serde_json::json!({
                "themeLight": id(&own.theme_light),
                "themeDark": id(&own.theme_dark),
                "mode": choice_name(&own.mode),
                "contrast": choice_name(&own.contrast),
                "motion": choice_name(&own.motion),
            })),
            "applies": if has_own { "app" } else { "suite" },
            "shown": {
                "theme": look.theme.as_str(),
                "name": look.name,
                "mode": name(&ModeChoice::from(look.mode)),
                "contrast": name(&ContrastChoice::from(look.contrast)),
                "motion": if look.reduced_motion { "reduced" } else { "full" },
            },
            "favorites": client.accepted().favorites.iter().map(|id| id.as_str()).collect::<Vec<_>>(),
            "notices": notices,
            "conflict": client.conflict().is_some(),
            "themes": themes,
        })
    }
}

/// Whose choice a theme command changes: the suite's (every Craft app that follows it) or DesignCraft's alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Suite,
    App,
}

impl Scope {
    /// The `scope` parameter: `suite` or `app`, else `default`.
    pub fn parse(params: &Value, default: Scope) -> Result<Scope, String> {
        match params.get("scope") {
            None | Some(Value::Null) => Ok(default),
            Some(Value::String(s)) if s == "suite" => Ok(Scope::Suite),
            Some(Value::String(s)) if s == "app" => Ok(Scope::App),
            Some(Value::String(other)) => Err(format!("unknown scope `{other}`: use suite or app")),
            Some(other) => Err(format!("unknown scope {other}: use \"suite\" or \"app\"")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DesignApp;
    use craft_theme::ColorToken as C;
    use craft_theme_store::{Op, Target};
    use serde_json::json;

    fn app() -> DesignApp {
        DesignApp::new(designcraft_engine::Session::new(), Default::default())
    }

    /// The framework's root colours after a frame with `app`'s root values, as a framework widget reads them.
    fn framework_tokens(app: &mut DesignApp) -> craft_theme::Tokens {
        let ctx = crate::test_window::context();
        let mut tokens = None;
        for _ in 0..2 {
            let mut input = egui::RawInput::default();
            app.raw_input_hook(&ctx, &mut input);
            let mut output = ctx.run_ui(input, |ui| tokens = Some((**craft_ui_widgets::runtime::env::Env::of(ui).tokens.tokens()).clone()));
            output.textures_delta.clear();
        }
        tokens.expect("a frame ran")
    }

    /// Every DesignCraft colour that is a plain suite token has the value the framework draws that token with.
    fn assert_one_path(app: &mut DesignApp, what: &str) {
        let t = app.appearance.look().tokens;
        let f = framework_tokens(app);
        let c = |token: C| {
            let [r, g, b, a] = f.color(token).0;
            egui::Color32::from_rgba_unmultiplied(r, g, b, a)
        };
        for (name, ours, token) in [
            ("panel", t.panel, C::SurfacePanel),
            ("app bar", t.app_bar, C::SurfaceChrome),
            ("input", t.input, C::SurfaceSunken),
            ("text", t.text, C::TextNormal),
            ("icon", t.icon, C::TextMuted),
            ("dim text", t.text_dim, C::TextFaint),
            ("hover", t.hover, C::StateHover),
            ("selected row", t.row_selected, C::StateSelected),
            ("pressed", t.tool_active, C::StatePressed),
            ("well", t.well, C::AccentSoft),
            ("pasteboard", t.pasteboard, C::SurfaceCanvas),
            ("accent", t.accent, C::AccentIndicator),
            ("border", t.border, C::LineBorder),
        ] {
            assert_eq!(ours, c(token), "{what}: {name} differs from the framework's {token:?}");
        }
    }

    #[test]
    fn native_colours_and_framework_widgets_resolve_one_theme() {
        let mut app = app();
        for level in Brightness::ALL {
            app.run("window.brightness", json!({"brightness": level.id()})).expect("a known level");
            assert_one_path(&mut app, level.id());
        }
        // A library theme from the suite, which no DesignCraft table knows.
        let client = app.appearance.client_mut();
        client.watch().request(Op::Import {
            bytes: craft_theme_store::testing::SAMPLE_THEME_JSON.as_bytes().into(),
            as_copy: false,
            show_in_apps: true,
        });
        client.sync();
        let id = theme_id(craft_theme_store::testing::SAMPLE_THEME_ID);
        assert!(client.in_library(&id), "the sample theme is in the library");
        app.appearance.pick(SelectionChange::theme_dark(id.clone()), Scope::Suite, &mut app.ui.theme);
        // The suite loads a library theme once it is picked; the frames after the pick show it.
        for _ in 0..8 {
            if app.appearance.look().theme == id {
                break;
            }
            app.appearance.sync(&mut app.ui.theme, SystemAppearance::default());
        }
        assert_eq!(app.appearance.look().theme, id);
        assert_one_path(&mut app, "library theme");
    }

    #[test]
    fn the_suite_knows_designcraft_by_its_app_id() {
        assert_eq!(designcraft().as_str(), APP_ID);
    }

    #[test]
    fn rules_set_designcraft_colours_apart_and_high_contrast_keeps_the_suites() {
        for level in [Brightness::Dark, Brightness::MediumDark, Brightness::MediumLight, Brightness::Light] {
            let t = level_look(level).tokens;
            assert_ne!(t.row_selected, t.panel, "{level:?}: a selected row shows");
            assert_ne!(t.pasteboard, t.panel, "{level:?}: the pasteboard is apart from the panels");
            assert_ne!(t.ruler, t.panel, "{level:?}: the ruler is apart from the panels");
            let sum = |c: egui::Color32| c.r() as u32 + c.g() as u32 + c.b() as u32;
            assert!(sum(t.tool_active) < sum(t.panel), "{level:?}: a pressed tool sinks");
        }
        let hc = level_look(Brightness::HighContrast);
        assert_eq!(hc.contrast, Contrast::High);
        assert!(
            app_id().and_then(|app| hc.def.as_ref()?.apps.get(&app)).is_none_or(|own| own.pins.dark.is_empty()),
            "high contrast shows the suite's own colours"
        );
    }

    #[test]
    fn a_saved_level_shows_as_its_theme_and_nothing_goes_to_the_suite() {
        for (level, theme, mode, contrast) in [
            (Brightness::Dark, PRO, Mode::Dark, Contrast::Standard),
            (Brightness::MediumDark, ARTCRAFT, Mode::Dark, Contrast::Standard),
            (Brightness::MediumLight, PRO_LIGHT_GRAY, Mode::Light, Contrast::Standard),
            (Brightness::Light, PRO, Mode::Light, Contrast::Standard),
            (Brightness::HighContrast, PRO, Mode::Dark, Contrast::High),
        ] {
            let saved = format!(r#"{{"brightness": "{level:?}"}}"#);
            let mut ui = crate::UiState::from_preferences_json(saved.as_bytes()).expect("an old ui.json reads");
            let mut appearance = Appearance::memory();
            appearance.sync(&mut ui.theme, SystemAppearance { contrast: Some(Contrast::Standard), ..SystemAppearance::default() });
            let look = appearance.look();
            assert_eq!((look.theme.as_str(), look.mode, look.contrast), (theme, mode, contrast), "{level:?}");
            assert_eq!(look.level(), level, "{level:?}: earlier versions read the same level back");
            assert!(appearance.client().accepted().suite.is_empty(), "{level:?}: migration writes nothing to the suite");
            assert!(ui.theme.theme_migrated);
        }
        // Without a saved level: DesignCraft's defaults.
        let mut ui = crate::UiState::from_preferences_json(b"{}").expect("an empty ui.json reads");
        let mut appearance = Appearance::memory();
        appearance.sync(&mut ui.theme, SystemAppearance::default());
        assert_eq!(appearance.look().level(), Brightness::MediumDark);
    }

    #[test]
    fn the_suites_choice_wins_over_a_saved_level_and_unknown_values_are_no_choice() {
        let saved = br#"{"brightness": "Dark", "contrast": 7, "appearanceMode": "sideways", "appTheme": "x"}"#;
        let mut ui = crate::UiState::from_preferences_json(saved).expect("unknown values don't fail the file");
        let mut appearance = Appearance::memory();
        appearance.client_mut().change(StoreScope::Suite, SelectionChange::theme_dark(theme_id("craft.graphite")));
        appearance.sync(&mut ui.theme, SystemAppearance::default());
        assert_eq!(appearance.look().theme.as_str(), "craft.graphite", "the suite's dark theme wins over the saved Dark");
        assert_eq!(appearance.look().mode, Mode::Dark, "the saved level fills the mode the suite hasn't chosen");
    }

    #[test]
    fn a_change_another_app_makes_restyles_designcraft() {
        let mut app = app();
        let ctx = crate::test_window::context();
        app.ui_setup(&ctx);
        let before = crate::theme::Tokens::get(&ctx);
        // As another app's pick reaches the suite: no DesignCraft command runs.
        app.appearance.client_mut().change(StoreScope::Suite, SelectionChange::mode(ModeChoice::Light));
        app.ui_setup(&ctx);
        let after = crate::theme::Tokens::get(&ctx);
        assert!(before.dark && !after.dark, "the next frame shows the light mode");
        assert_ne!(before.panel, after.panel);
        assert_eq!(app.ui.theme.appearance_mode.as_deref(), Some("light"), "DesignCraft's record follows the suite");
    }

    #[test]
    fn an_unknown_theme_is_refused_and_changes_nothing() {
        let mut app = app();
        app.run("window.theme", json!({"theme": "craft.graphite"})).expect("a built-in theme");
        let before = app.appearance.look().clone();
        let suite = app.appearance.client().accepted().suite.clone();
        let err = app.run("window.theme", json!({"theme": "craft.no-such-theme"})).expect_err("an unknown theme is refused");
        assert!(err.contains("craft.no-such-theme"), "the error names the theme: {err}");
        assert_eq!(app.appearance.look().theme, before.theme);
        assert_eq!(app.appearance.look().tokens, before.tokens);
        assert_eq!(app.appearance.client().accepted().suite, suite, "nothing goes to the suite");
    }

    #[test]
    fn designcrafts_own_theme_leaves_the_suite_alone_until_turned_off() {
        let mut app = app();
        app.run("window.theme", json!({"theme": "craft.graphite"})).expect("a suite pick");
        let suite = app.appearance.client().accepted().suite.clone();
        let suite_look = app.appearance.look().clone();

        app.run("window.theme", json!({"theme": PRO, "scope": "app"})).expect("DesignCraft's own pick");
        assert_ne!(app.appearance.look().theme, suite_look.theme, "DesignCraft shows its own theme");
        assert_eq!(app.appearance.client().accepted().suite, suite, "the suite keeps its choice");
        let report = app.run("window.appearance", json!({})).expect("a report");
        assert_eq!(report["applies"], "app");
        assert_eq!(report["suite"]["themeDark"], suite_look.theme.as_str(), "the report keeps the suite's choice apart");

        app.run("window.theme", json!({"theme": null, "scope": "app"})).expect("own choice off");
        assert_eq!(app.appearance.look().theme, suite_look.theme, "the suite's choice shows again");
        assert_eq!(app.appearance.look().tokens, suite_look.tokens);
        assert_eq!(app.run("window.appearance", json!({})).expect("a report")["applies"], "suite");
    }

    #[test]
    fn a_pick_without_scope_goes_to_designcrafts_own_choice_while_it_is_on() {
        let mut app = app();
        app.run("window.theme", json!({"theme": "craft.graphite", "scope": "app"})).expect("DesignCraft's own pick");
        let suite = app.appearance.client().accepted().suite.clone();
        let own_look = app.appearance.look().clone();

        app.run("window.theme", json!({"theme": PRO})).expect("a pick without scope");
        assert_ne!(app.appearance.look().theme, own_look.theme, "DesignCraft shows the pick");
        assert_eq!(app.appearance.client().accepted().suite, suite, "the suite keeps its choice");
    }

    #[test]
    fn a_single_variant_pick_switches_the_mode_so_it_shows_even_with_a_draft_open() {
        let mut app = app();
        app.run("window.appearanceMode", json!({"mode": "light"})).expect("light mode");
        app.run("window.theme", json!({"theme": "craft.one-dark"})).expect("a dark-only built-in");
        assert_eq!(app.appearance.look().theme.as_str(), "craft.one-dark", "the pick shows");

        // Preferences holds a draft that shows dark; a light-only pick from the menu still shows.
        app.appearance.draft_mut().change = SelectionChange::mode(ModeChoice::Dark);
        app.appearance.sync(&mut app.ui.theme, SystemAppearance::default());
        app.run("window.theme", json!({"theme": PRO_LIGHT_GRAY})).expect("a light-only built-in");
        assert_eq!(app.appearance.look().theme.as_str(), PRO_LIGHT_GRAY, "the pick shows over the draft");
    }

    #[test]
    fn high_contrast_toggles_the_suites_contrast() {
        let mut app = app();
        let item = json!({"contrast": "toggle"});
        app.run("window.contrast", item.clone()).expect("toggle on");
        assert!(app.appearance.high_contrast_chosen());
        assert_ne!(app.appearance.look().contrast, Contrast::Standard, "high contrast shows");
        app.run("window.contrast", item).expect("toggle off");
        assert!(!app.appearance.high_contrast_chosen());
    }

    #[test]
    fn a_contrast_without_scope_reaches_designcrafts_own_contrast_once_it_has_one() {
        let mut app = app();
        app.run("window.contrast", json!({"contrast": "high", "scope": "app"})).expect("DesignCraft's own contrast");
        assert!(app.appearance.high_contrast_chosen());
        app.run("window.contrast", json!({"contrast": "toggle"})).expect("toggle");
        assert!(!app.appearance.high_contrast_chosen(), "the toggle changes the contrast that shows");
    }

    #[test]
    fn an_unknown_level_is_refused_and_changes_nothing() {
        let mut app = app();
        let before = app.appearance.look().clone();
        assert!(app.run("window.brightness", json!({"brightness": "nope"})).is_err());
        assert!(app.run("window.brightness", json!({})).is_err());
        assert_eq!(app.appearance.look().tokens, before.tokens);
        assert!(app.appearance.client().accepted().suite.is_empty());
    }
    /// A pick the Appearance group made in the draft, for `target`.
    fn page_picks_dark(app: &mut DesignApp, theme: &str, target: Target) {
        let draft = app.appearance.draft_mut();
        draft.target = target;
        draft.change =
            std::mem::take(&mut draft.change).then(SelectionChange::theme_dark(theme_id(theme)).then(SelectionChange::mode(ModeChoice::Dark)));
        app.appearance.draft_changed();
        app.appearance.sync(&mut app.ui.theme, SystemAppearance::default());
    }

    #[test]
    fn a_page_pick_shows_at_once_without_a_write_and_cancel_goes_back() {
        let mut app = app();
        app.appearance.sync(&mut app.ui.theme, SystemAppearance::default());
        let opened = app.appearance.look().theme.clone();
        let suite = app.appearance.client().accepted().suite.clone();
        let other = if opened.as_str() == "craft.graphite" { PRO } else { "craft.graphite" };

        page_picks_dark(&mut app, other, Target::AllApps);
        assert_eq!(app.appearance.look().theme.as_str(), other, "the pick shows at once");
        assert_eq!(app.appearance.client().accepted().suite, suite, "nothing is written before OK");

        app.appearance.drop_draft();
        app.appearance.sync(&mut app.ui.theme, SystemAppearance::default());
        assert_eq!(app.appearance.look().theme, opened, "Cancel goes back to the theme Preferences opened with");
    }

    #[test]
    fn ok_writes_all_apps_to_the_suite_and_this_app_to_designcrafts_own_choice() {
        let mut app = app();
        app.appearance.sync(&mut app.ui.theme, SystemAppearance::default());
        page_picks_dark(&mut app, "craft.graphite", Target::AllApps);
        app.appearance.commit_draft(&mut app.ui.theme);
        assert_eq!(
            app.appearance.client().accepted().suite.theme_dark.as_ref().map(ThemeId::as_str),
            Some("craft.graphite"),
            "the suite has the pick"
        );
        assert!(!app.appearance.has_draft());

        let suite = app.appearance.client().accepted().suite.clone();
        page_picks_dark(&mut app, PRO, Target::ThisApp);
        app.appearance.commit_draft(&mut app.ui.theme);
        assert_eq!(app.appearance.client().accepted().suite, suite, "for this app the suite is unchanged");
        assert_eq!(app.appearance.look().theme.as_str(), PRO, "DesignCraft shows its own pick");
        let own = app.appearance.client().accepted().entry(&StoreScope::App(designcraft()));
        assert_eq!(own.theme_dark.as_ref().map(ThemeId::as_str), Some(PRO), "the suite keeps DesignCraft's own choice");
        assert!(app.appearance.own_on());
    }

    #[test]
    fn designcrafts_own_choice_and_favourites_from_ui_json_go_to_the_suite() {
        let saved = br#"{"appTheme": {"dark": "craft.graphite", "mode": "dark"}, "favoriteThemes": ["craft.pro"]}"#;
        let mut ui = crate::UiState::from_preferences_json(saved).expect("a ui.json with an own choice reads");
        let mut appearance = Appearance::memory();
        appearance.sync(&mut ui.theme, SystemAppearance::default());
        let own = appearance.client().accepted().entry(&StoreScope::App(designcraft()));
        assert_eq!(own.theme_dark.as_ref().map(ThemeId::as_str), Some("craft.graphite"), "the own theme is DesignCraft's entry");
        assert!(appearance.client().accepted().suite.is_empty(), "the suite's own choice is left alone");
        assert!(appearance.client().accepted().favorites.contains(&theme_id(PRO)), "the favourite is the suite's");
        assert_eq!(appearance.look().theme.as_str(), "craft.graphite");
        // A suite in memory forgets at quit: the record keeps both for the next start.
        assert_eq!(ui.theme.app_theme.as_ref().and_then(|own| own.dark.as_deref()), Some("craft.graphite"));
        assert_eq!(ui.theme.favorite_themes, [PRO]);
    }

    #[test]
    fn a_change_from_outside_the_page_is_announced_and_a_page_pick_is_not() {
        let mut app = app();
        app.appearance.sync(&mut app.ui.theme, SystemAppearance::default());
        assert!(app.appearance.take_announcement().is_none(), "the first look is not news");
        page_picks_dark(&mut app, "craft.graphite", Target::ThisApp);
        assert!(app.appearance.take_announcement().is_none(), "the group says its own pick");
        app.run("window.theme", json!({"theme": PRO})).expect("a command");
        assert!(app.appearance.take_announcement().is_some_and(|(name, _)| name.contains("Pro")), "a command's change is said");
    }
}
