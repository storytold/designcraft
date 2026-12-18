//! Design tokens (InDesign's four interface brightness levels), fonts and egui style.

use std::sync::Arc;

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Visuals};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Brightness {
    Dark,
    #[default]
    MediumDark,
    MediumLight,
    Light,
    /// Accessibility: black chrome, white text, yellow selection and focus.
    HighContrast,
}

impl Brightness {
    pub const ALL: [Brightness; 5] = [Brightness::Dark, Brightness::MediumDark, Brightness::MediumLight, Brightness::Light, Brightness::HighContrast];
    pub fn label(self) -> &'static str {
        match self {
            Brightness::Dark => "Dark",
            Brightness::MediumDark => "Medium Dark",
            Brightness::MediumLight => "Medium Light",
            Brightness::Light => "Light",
            Brightness::HighContrast => "High Contrast",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Brightness::Dark => "dark",
            Brightness::MediumDark => "mediumDark",
            Brightness::MediumLight => "mediumLight",
            Brightness::Light => "light",
            Brightness::HighContrast => "highContrast",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.id().eq_ignore_ascii_case(s) || b.label().eq_ignore_ascii_case(s))
    }
}

/// Every colour the UI uses. Widgets never hard-code colours.
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub dark: bool,
    pub app_bar: Color32,
    pub panel: Color32,
    pub panel_darker: Color32,
    pub input: Color32,
    pub input_border: Color32,
    pub divider: Color32,
    pub text: Color32,
    pub text_strong: Color32,
    pub text_dim: Color32,
    pub text_disabled: Color32,
    pub icon: Color32,
    pub hover: Color32,
    pub tool_active: Color32,
    pub accent: Color32,
    pub accent_strong: Color32,
    pub row_selected: Color32,
    pub pasteboard: Color32,
    pub ruler: Color32,
    pub ruler_tick: Color32,
    pub tab_inactive: Color32,
    pub button: Color32,
    pub radius: u8,
    /// 1 pt chrome edges.
    pub border: Color32,
    /// Outline of fields and buttons.
    pub field_border: Color32,
    /// Active tool / toggle well.
    pub well: Color32,
    pub well_rim: Color32,
    pub ruler_text: Color32,
    pub section_divider: Color32,
    /// Panel tab strips, doc-tab bar, dock headers.
    pub tab_strip: Color32,
    /// Smart guides and spacing marks drawn over the page.
    pub smart_guide: Color32,
    /// Measurement labels on the canvas (smart dimensions, gaps).
    pub measure_bg: Color32,
    pub measure_text: Color32,
    /// The readout beside the cursor while drawing, moving or measuring ("W: 3.13 cm"): InDesign's
    /// light grey box, with dark text in every brightness but High Contrast.
    pub readout_bg: Color32,
    pub readout_text: Color32,
    /// Live-corner widget and corner diamonds.
    pub live_corner: Color32,
    /// Flattener Preview's highlight over the page.
    pub flattener_highlight: Color32,
    /// The Windows caption Close button when hovered, and its glyph.
    pub caption_close: Color32,
    pub caption_close_text: Color32,
}

fn hex(s: u32) -> Color32 {
    Color32::from_rgb((s >> 16) as u8, (s >> 8) as u8, s as u8)
}

impl Tokens {
    pub fn for_brightness(b: Brightness) -> Self {
        let dark = Tokens {
            dark: true,
            app_bar: hex(0x262626),
            panel: hex(0x323232),
            panel_darker: hex(0x282828),
            input: hex(0x1f1f1f),
            input_border: hex(0x4a4a4a),
            divider: hex(0x1e1e1e),
            text: hex(0xd8d8d8),
            text_strong: hex(0xf2f2f2),
            text_dim: hex(0xa3a3a3),
            text_disabled: hex(0x6a6a6a),
            icon: hex(0xc8c8c8),
            hover: hex(0x424242),
            tool_active: hex(0x1b1b1b),
            accent: hex(0x378ef0),
            accent_strong: hex(0x1473e6),
            row_selected: hex(0x2d4f7c),
            pasteboard: hex(0x232323),
            ruler: hex(0x2e2e2e),
            ruler_tick: hex(0x9a9a9a),
            tab_inactive: hex(0x262626),
            button: hex(0x404040),
            radius: 1,
            border: hex(0x1e1e1e),
            field_border: hex(0x5a5a5a),
            well: hex(0x1b1b1b),
            well_rim: hex(0x3a3a3a),
            ruler_text: hex(0xd8d8d8),
            section_divider: hex(0x282828),
            tab_strip: hex(0x282828),
            smart_guide: hex(0x00c853),
            measure_bg: Color32::from_rgba_unmultiplied(70, 70, 70, 230),
            measure_text: Color32::WHITE,
            readout_bg: hex(0xa8a8a8),
            readout_text: hex(0x1e1e1e),
            live_corner: hex(0xffe500),
            flattener_highlight: Color32::from_rgba_unmultiplied(230, 30, 30, 110),
            caption_close: hex(0xc42b1c),
            caption_close_text: Color32::WHITE,
        };
        match b {
            Brightness::Dark => dark,
            // Measured from InDesign 2026 (plan/indesign/11-observed-ui.md §1).
            Brightness::MediumDark => Tokens {
                app_bar: hex(0x535353),
                panel: hex(0x535353),
                panel_darker: hex(0x424242),
                input: hex(0x454545),
                input_border: hex(0x747474),
                divider: hex(0x4b4b4b),
                text: hex(0xffffff),
                text_strong: hex(0xffffff),
                text_dim: hex(0xb0b0b0),
                text_disabled: hex(0x8a8a8a),
                icon: hex(0xc2c2c2),
                hover: hex(0x606060),
                tool_active: hex(0x303030),
                row_selected: hex(0x4a6a92),
                pasteboard: hex(0x5e5e5e),
                ruler: hex(0x1f1f1f),
                ruler_tick: hex(0x858585),
                tab_inactive: hex(0x424242),
                button: hex(0x535353),
                border: hex(0x383838),
                field_border: hex(0x747474),
                well: hex(0x303030),
                well_rim: hex(0x565656),
                ruler_text: hex(0xffffff),
                section_divider: hex(0x4b4b4b),
                tab_strip: hex(0x424242),
                ..dark
            },
            Brightness::MediumLight => Tokens {
                dark: false,
                app_bar: hex(0xa8a8a8),
                panel: hex(0xb8b8b8),
                panel_darker: hex(0xaaaaaa),
                input: hex(0xd6d6d6),
                input_border: hex(0x8c8c8c),
                divider: hex(0x9c9c9c),
                text: hex(0x1e1e1e),
                text_strong: hex(0x000000),
                text_dim: hex(0x3c3c3c),
                text_disabled: hex(0x7a7a7a),
                icon: hex(0x2a2a2a),
                hover: hex(0xc8c8c8),
                tool_active: hex(0x9a9a9a),
                row_selected: hex(0x8eb2e0),
                pasteboard: hex(0xa0a0a0),
                ruler: hex(0xc0c0c0),
                ruler_tick: hex(0x3a3a3a),
                tab_inactive: hex(0xa6a6a6),
                button: hex(0xb8b8b8),
                border: hex(0x8c8c8c),
                field_border: hex(0x7a7a7a),
                well: hex(0x9a9a9a),
                well_rim: hex(0x8a8a8a),
                ruler_text: hex(0x1e1e1e),
                section_divider: hex(0x9c9c9c),
                tab_strip: hex(0xa6a6a6),
                ..dark
            },
            Brightness::Light => Tokens {
                dark: false,
                app_bar: hex(0xe4e4e4),
                panel: hex(0xf0f0f0),
                panel_darker: hex(0xe2e2e2),
                input: hex(0xffffff),
                input_border: hex(0xb4b4b4),
                divider: hex(0xd0d0d0),
                text: hex(0x1e1e1e),
                text_strong: hex(0x000000),
                text_dim: hex(0x555555),
                text_disabled: hex(0x9a9a9a),
                icon: hex(0x2c2c2c),
                hover: hex(0xdddddd),
                tool_active: hex(0xcfcfcf),
                row_selected: hex(0xc4dbf7),
                pasteboard: hex(0xd4d4d4),
                ruler: hex(0xf2f2f2),
                ruler_tick: hex(0x4a4a4a),
                tab_inactive: hex(0xdcdcdc),
                button: hex(0xf0f0f0),
                border: hex(0xc4c4c4),
                field_border: hex(0xa8a8a8),
                well: hex(0xcfcfcf),
                well_rim: hex(0xbdbdbd),
                ruler_text: hex(0x1e1e1e),
                section_divider: hex(0xd0d0d0),
                tab_strip: hex(0xe2e2e2),
                ..dark
            },
            Brightness::HighContrast => Tokens {
                app_bar: hex(0x000000),
                panel: hex(0x000000),
                panel_darker: hex(0x000000),
                input: hex(0x000000),
                input_border: hex(0xffffff),
                divider: hex(0xffffff),
                text: hex(0xffffff),
                text_strong: hex(0xffffff),
                text_dim: hex(0xe6e6e6),
                text_disabled: hex(0xa0a0a0),
                icon: hex(0xffffff),
                hover: hex(0x3d3d00),
                tool_active: hex(0x5c5c00),
                accent: hex(0xffeb3b),
                accent_strong: hex(0xffd600),
                row_selected: hex(0x5c5c00),
                pasteboard: hex(0x1a1a1a),
                ruler: hex(0x000000),
                ruler_tick: hex(0xffffff),
                tab_inactive: hex(0x000000),
                button: hex(0x000000),
                border: hex(0xffffff),
                field_border: hex(0xffffff),
                well: hex(0x5c5c00),
                well_rim: hex(0xffeb3b),
                ruler_text: hex(0xffffff),
                section_divider: hex(0xffffff),
                tab_strip: hex(0x000000),
                // White on InDesign's grey is too faint here: black, as the rest of the chrome.
                readout_bg: hex(0x000000),
                readout_text: Color32::WHITE,
                ..dark
            },
        }
    }
}

/// Install the UI fonts for the interface language `lang` (it orders the CJK fallbacks).
/// Returns false while the installed fonts are still being cataloged: the built-in faces are
/// installed without waiting, and the caller installs again once they are (see
/// [`system_fonts_ready`]) to add the installed faces for the scripts they lack.
pub fn install_fonts(ctx: &egui::Context, lang: &str) -> bool {
    let craft = designcraft_fonts::CRAFT_FONTS;
    let mut defs = font_definitions(craft, lang);
    let system = system_ui_fonts(craft);
    let found = system.is_some();
    if let Some(system) = &system {
        add_system_fallbacks(&mut defs, system, lang);
    }
    note_framework_faces(ctx);
    ctx.set_fonts(defs);
    found
}

/// Tells the framework which faces the interface draws with. Its strong roles (section headings, titles, strong body
/// text) draw in the `semibold` family only when the stack it installed has one, and its rows take the line height of
/// the face that leads the proportional family; the app's own definitions, given to egui after this, do not tell it.
/// So a framework stack of the app's three faces is installed first, and the app's full definitions (its CJK, Arabic
/// and system fallbacks, under the same family names) replace it before the next pass.
fn note_framework_faces(ctx: &egui::Context) {
    use craft_ui_widgets::fonts::{Family, FontRef, I18nScripts, SEMIBOLD, SystemFonts, UiFonts};
    let scripts = I18nScripts;
    UiFonts::new(&scripts)
        .app_face("ui", FontData::from_static(include_bytes!("../../../assets/fonts/SourceSans3-Regular.ttf")), &[FontRef::proportional()])
        .app_face("ui-semibold", FontData::from_static(include_bytes!("../../../assets/fonts/SourceSans3-Semibold.ttf")), &[FontRef::named(SEMIBOLD)])
        .app_face("mono", FontData::from_static(include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf")), &[FontRef::monospace()])
        .family(Family::named(SEMIBOLD).weight(600))
        .system_fonts(SystemFonts::Off)
        .install(ctx);
}

/// Whether [`install_fonts`] would find the installed fonts cataloged and their faces read.
pub fn system_fonts_ready() -> bool {
    if !designcraft_fonts::FontDb::global().system_fonts_cataloged() {
        return false;
    }
    // The first frame may have come before the scan finished: start reading the faces now.
    #[cfg(not(target_arch = "wasm32"))]
    if !cfg!(test) {
        read_ui_fonts(designcraft_fonts::CRAFT_FONTS);
    }
    cfg!(test) || SYSTEM_FACES.get().is_some()
}

/// An installed font the UI falls back to for a script the built-in faces lack.
#[derive(Clone)]
pub(crate) struct SystemFont {
    /// The ISO 15924 code of the script it is for ("Jpan", "Kore", "Taml"…).
    script: &'static str,
    /// Also selected for Arabic, even if this family was first found for another script.
    arabic: bool,
    family: String,
    /// The face as egui takes it, on the UI face's baseline. Shared: installing the fonts again
    /// (another interface language) doesn't copy the file.
    data: Arc<FontData>,
}

impl SystemFont {
    pub(crate) fn new(script: &'static str, family: String, bytes: Vec<u8>, index: u32) -> Self {
        let tweak = baseline_tweak(&bytes, index);
        SystemFont { script, arabic: script == "Arab", family, data: Arc::new(FontData { index, tweak, ..FontData::from_owned(bytes) }) }
    }
}

/// Installed UI faces (sans serif) per script, with a character every face of the script has:
/// the first listed family that is installed and covers the character, macOS families first,
/// then Windows, then Linux. One family can serve several scripts (Nirmala UI covers the Indic
/// scripts); it is added once.
const SYSTEM_UI_FONTS: &[(&str, char, &[&str])] = &[
    (
        "Jpan",
        'あ',
        &[
            "Hiragino Sans",
            "Hiragino Kaku Gothic ProN",
            "Yu Gothic UI",
            "Yu Gothic",
            "Meiryo",
            "MS Gothic",
            "Noto Sans CJK JP",
            "Noto Sans JP",
            "Source Han Sans JP",
            "IPAexGothic",
            "Droid Sans Fallback",
        ],
    ),
    ("Hans", '中', &["PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", "Noto Sans CJK SC", "Source Han Sans SC", "WenQuanYi Micro Hei"]),
    // Traditional Chinese and Korean: font menus list those families under their native names.
    ("Hant", '中', &["PingFang TC", "Microsoft JhengHei", "Noto Sans CJK TC", "Source Han Sans TC"]),
    ("Kore", '한', &["Apple SD Gothic Neo", "Malgun Gothic", "Noto Sans CJK KR", "Noto Sans KR", "Source Han Sans K", "NanumGothic", "UnDotum"]),
    // Scripts the built-in faces lack, after the CJK ones (text in the Story Editor, font names).
    ("Taml", 'த', &["Tamil Sangam MN", "Tamil MN", "Nirmala UI", "Latha", "Noto Sans Tamil", "Noto Sans Tamil UI", "Lohit Tamil"]),
    ("Deva", 'क', &["Kohinoor Devanagari", "Devanagari Sangam MN", "Nirmala UI", "Mangal", "Noto Sans Devanagari", "Lohit Devanagari"]),
    ("Beng", 'ক', &["Kohinoor Bangla", "Bangla Sangam MN", "Nirmala UI", "Vrinda", "Noto Sans Bengali", "Lohit Bengali"]),
    ("Gujr", 'ક', &["Kohinoor Gujarati", "Gujarati Sangam MN", "Nirmala UI", "Shruti", "Noto Sans Gujarati", "Lohit Gujarati"]),
    ("Guru", 'ਕ', &["Gurmukhi Sangam MN", "Gurmukhi MN", "Nirmala UI", "Raavi", "Noto Sans Gurmukhi", "Lohit Gurmukhi"]),
    ("Knda", 'ಕ', &["Kannada Sangam MN", "Nirmala UI", "Tunga", "Noto Sans Kannada", "Lohit Kannada"]),
    ("Mlym", 'ക', &["Malayalam Sangam MN", "Nirmala UI", "Kartika", "Noto Sans Malayalam", "Lohit Malayalam"]),
    ("Telu", 'క', &["Kohinoor Telugu", "Telugu Sangam MN", "Nirmala UI", "Gautami", "Noto Sans Telugu", "Lohit Telugu"]),
    ("Orya", 'କ', &["Oriya Sangam MN", "Nirmala UI", "Kalinga", "Noto Sans Oriya", "Lohit Odia"]),
    ("Sinh", 'ක', &["Sinhala Sangam MN", "Nirmala UI", "Iskoola Pota", "Noto Sans Sinhala", "LKLUG"]),
    ("Thai", 'ก', &["Thonburi", "Leelawadee UI", "Tahoma", "Noto Sans Thai", "Loma"]),
    ("Khmr", 'ក', &["Khmer Sangam MN", "Leelawadee UI", "Khmer UI", "Noto Sans Khmer", "Khmer OS"]),
    ("Laoo", 'ກ', &["Lao Sangam MN", "Leelawadee UI", "Lao UI", "Noto Sans Lao", "Phetsarath OT"]),
    ("Mymr", 'က', &["Myanmar Sangam MN", "Myanmar Text", "Noto Sans Myanmar", "Padauk"]),
    // Arabic UI runs need a real face even when the optional craft-fonts input is absent.
    ("Arab", '\u{0645}', &["Geeza Pro", "Al Bayan", "Segoe UI", "Tahoma", "Noto Sans Arabic", "Noto Naskh Arabic", "DejaVu Sans"]),
    ("Hebr", 'א', &["Arial Hebrew", "Segoe UI", "Noto Sans Hebrew", "DejaVu Sans"]),
    ("Armn", 'Ա', &["Mshtakan", "Segoe UI", "Sylfaen", "Noto Sans Armenian", "DejaVu Sans"]),
    ("Geor", 'ა', &["Segoe UI", "Sylfaen", "Noto Sans Georgian", "DejaVu Sans"]),
    ("Ethi", 'አ', &["Kefa", "Ebrima", "Nyala", "Noto Sans Ethiopic", "Abyssinica SIL"]),
];

/// The installed faces for the scripts `craft` (the built-in craft-fonts) doesn't cover, so the
/// interface shows Japanese and Chinese without the craft-fonts build input, and Korean,
/// Traditional Chinese (font names in the font menus), Indic, Southeast Asian and other scripts
/// in any build. egui can't find system fonts itself; the document font scan (not on the web)
/// does.
///
/// Reading them opens the fallback faces' files — several megabytes each for the CJK ones, tens
/// of megabytes in all — so on the desktop they are read on their own thread ([`read_ui_fonts`])
/// and the interface keeps the built-in faces until they arrive. `None` while that runs.
fn system_ui_fonts(craft: &'static [designcraft_fonts::CraftFont]) -> Option<Vec<SystemFont>> {
    let db = designcraft_fonts::FontDb::global();
    // Never wait for the font scan here (the first frame): it runs in the background, and the
    // faces are read once, when it is done.
    if !db.system_fonts_cataloged() && !cfg!(test) {
        db.scan_in_background();
        return None;
    }
    if cfg!(test) {
        // Tests install controlled faces in the process-wide database (`testing::font_with`),
        // so the set cannot be cached across them; a cached empty first call would otherwise
        // hide every face a later test adds. Cataloging here is a no-op once it is done (the
        // web has no system fonts).
        #[cfg(not(target_arch = "wasm32"))]
        let _ = db.load_system_fonts();
        return Some(installed_ui_fonts(db, craft));
    }
    if let Some(faces) = SYSTEM_FACES.get() {
        return Some(faces.clone());
    }
    #[cfg(not(target_arch = "wasm32"))]
    read_ui_fonts(craft);
    #[cfg(target_arch = "wasm32")]
    {
        // The web has no threads, and only its few bundled fonts.
        let _ = SYSTEM_FACES.set(installed_ui_fonts(db, craft));
    }
    SYSTEM_FACES.get().cloned()
}

/// The installed fallback faces, once read.
static SYSTEM_FACES: std::sync::OnceLock<Vec<SystemFont>> = std::sync::OnceLock::new();

/// Read the installed faces on their own thread: the first frame draws with the built-in faces
/// meanwhile, and the app's existing retry installs them once [`system_fonts_ready`] says so.
#[cfg(not(target_arch = "wasm32"))]
fn read_ui_fonts(craft: &'static [designcraft_fonts::CraftFont]) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let read = move || installed_ui_fonts(designcraft_fonts::FontDb::global(), craft);
        if let Err(e) = std::thread::Builder::new().name("ui-fonts".into()).spawn(move || {
            let _ = SYSTEM_FACES.set(read());
        }) {
            // No thread to spare: read them here.
            log::warn!("reading the installed interface fonts here: {e}");
            let _ = SYSTEM_FACES.set(read());
        }
    });
}

/// The faces of [`SYSTEM_UI_FONTS`] that `db` has, for the scripts `craft` doesn't cover.
fn installed_ui_fonts(db: &designcraft_fonts::FontDb, craft: &[designcraft_fonts::CraftFont]) -> Vec<SystemFont> {
    let mut faces: Vec<SystemFont> = Vec::new();
    for (script, sample, families) in SYSTEM_UI_FONTS {
        if craft.iter().any(|f| f.scripts.contains(script)) {
            continue;
        }
        let found = families.iter().find_map(|family| {
            if !db.has_family(family) {
                return None;
            }
            let face = db.face(family, "Regular");
            // Keep the requested family, and leave bundled document faces to the craft UI stack.
            (face.family.eq_ignore_ascii_case(family)
                && !matches!(&face.source, designcraft_fonts::FontSource::Bundled)
                && !face.data().is_empty()
                && face.covers(*sample))
            .then_some((family, face))
        });
        let Some((family, face)) = found else { continue };
        if let Some(existing) = faces.iter_mut().find(|f| f.family.eq_ignore_ascii_case(family)) {
            // A shared face retains its first script's ordering and its one allocation.
            // Record Arabic separately so its shaping families can still prefer the face.
            existing.arabic |= *script == "Arab";
        } else {
            faces.push(shared_system_font(script, family, &face));
        }
    }
    faces
}

/// The [`SystemFont`] of an installed `face` for `script` under `family`, made once per process
/// and shared after that. Tests read the installed faces each time they install the fonts
/// ([`system_ui_fonts`]), and a copy of a CJK face is tens of MB: a copy for every egui context
/// a test run makes added up to gigabytes. Faces are kept by their process-unique id.
fn shared_system_font(script: &'static str, family: &str, face: &designcraft_fonts::FontFace) -> SystemFont {
    use std::sync::{Mutex, PoisonError};
    static MADE: Mutex<Vec<(u32, SystemFont)>> = Mutex::new(Vec::new());
    let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    let held = made.iter().find(|(id, font)| *id == face.id() && font.script == script && font.family == family);
    if let Some((_, font)) = held {
        return font.clone();
    }
    let font = SystemFont::new(script, family.to_string(), face.data().to_vec(), face.index());
    made.push((face.id(), font.clone()));
    font
}

/// The UI face every family starts with (Source Sans 3; the semibold shares its line metrics).
const UI_FONT: &[u8] = include_bytes!("../../../assets/fonts/SourceSans3-Regular.ttf");

/// The tweak that puts a fallback face's baseline on the UI face's. egui centres a fallback's
/// line height in the primary's instead (`pos.y = ascent + (line height − its line height) / 2`),
/// so a CJK face with a taller ascent or a larger line gap would sit above or below the Latin
/// text beside it. Shifts are in ems of the font size.
pub(crate) fn baseline_tweak(face: &[u8], index: u32) -> egui::FontTweak {
    let metrics = |data: &[u8], i: u32| {
        designcraft_fonts::line_metrics(data, i).map(|(upem, ascent, descent, gap)| (ascent / upem, (ascent - descent + gap) / upem))
    };
    let shift = match (metrics(UI_FONT, 0), metrics(face, index)) {
        (Some((ap, hp)), Some((af, hf))) => ap - (af + 0.5 * (hp - hf)),
        _ => 0.0,
    };
    egui::FontTweak { y_offset_factor: if shift.is_finite() { shift.clamp(-0.5, 0.5) } else { 0.0 }, ..Default::default() }
}

/// The script whose letterforms the interface language `lang` prefers for Han characters, Kana
/// and Hangul: "Jpan", "Hans", "Hant" or "Kore". Languages without a CJK preference use Japanese
/// forms, the app's default CJK face.
fn cjk_script(lang: &str) -> &'static str {
    match lang {
        "zh" | "zh-hans" | "zh-cn" => "Hans",
        "zh-hant" | "zh-tw" | "zh-hk" => "Hant",
        "ko" => "Kore",
        _ => "Jpan",
    }
}

/// Add installed faces `system` to every family in the interface language's order: the faces of
/// its script (`cjk_script`) go before the built-in CJK faces, so Han characters take that
/// language's forms (Traditional Chinese, Korean); the other CJK faces go at the end, then the
/// other scripts' faces.
pub(crate) fn add_system_fallbacks(fonts: &mut FontDefinitions, system: &[SystemFont], lang: &str) {
    let name = |f: &SystemFont| format!("system-{}", f.family);
    for f in system {
        fonts.font_data.insert(name(f), f.data.clone());
    }
    let first = cjk_script(lang);
    let preferred: Vec<String> = system.iter().filter(|f| f.script == first).map(name).collect();
    const CJK: [&str; 4] = ["Jpan", "Hans", "Hant", "Kore"];
    let rest: Vec<String> = CJK
        .iter()
        .filter(|s| **s != first)
        .flat_map(|s| system.iter().filter(move |f| f.script == *s))
        .chain(system.iter().filter(|f| !CJK.contains(&f.script)))
        .map(name)
        .collect();
    for (family, stack) in fonts.families.iter_mut() {
        // The Arabic families keep their own order (see `font_definitions`).
        let arabic = matches!(family, FontFamily::Name(n) if n.starts_with("arabic"));
        let mono_fallback = |stack: &[String]| stack.iter().position(|n| n == "mono").filter(|&i| i > 0).unwrap_or(stack.len());
        let at = if arabic { mono_fallback(stack) } else { stack.iter().position(|n| n.starts_with("craft-")).unwrap_or(mono_fallback(stack)) };
        stack.splice(at..at, preferred.iter().cloned());
        let at = mono_fallback(stack);
        stack.splice(at..at, rest.iter().cloned());
        if arabic {
            // Keep Arabic letters and spaces in one face for shaping, as the craft stack does.
            // Discovery omits scripts supplied by craft-fonts, so their precedence is unchanged.
            let arabic_faces: Vec<_> = system.iter().filter(|f| f.arabic).map(name).collect();
            stack.retain(|n| !arabic_faces.contains(n));
            stack.splice(0..0, arabic_faces);
        }
    }
}

/// The UI fonts: the app's own, then the craft-fonts faces from `craft` (empty without
/// `CRAFT_FONTS_DIR`) as fallbacks at the end of every family: Japanese (BIZ UDPGothic first) and
/// Simplified Chinese, in the interface language's order, then Arabic and Georgian. The `arabic` families
/// put the Arabic face first for right-to-left runs. egui has no system-font discovery, so
/// without craft-fonts CJK, Arabic and Georgian UI text has no glyphs.
pub(crate) fn font_definitions(craft: &'static [designcraft_fonts::CraftFont], lang: &str) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, data: &'static [u8]| {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
    };
    // egui's last-resort faces (Ubuntu-Light, egui-icons and, with `monochrome_emoji_fonts`,
    // NotoEmoji-Regular and emoji-icon-font): every family ends with them so a glyph outside
    // the requested face and the script faces (☰, ⚠, 📋) is not tofu. Captured before the
    // interface face is added.
    let last_resort: Vec<String> = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    add(&mut fonts, "ui", include_bytes!("../../../assets/fonts/SourceSans3-Regular.ttf"));
    add(&mut fonts, "ui-semibold", include_bytes!("../../../assets/fonts/SourceSans3-Semibold.ttf"));
    add(&mut fonts, "mono", include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf"));
    // The hidden-character marks: one family per stroke weight (see `canvas::hidden_marks`).
    let hidden: [(usize, &'static [u8]); 3] = [
        (1, include_bytes!("../../../assets/fonts/hidden-chars/DesignCraftHidden1.ttf")),
        (3, include_bytes!("../../../assets/fonts/hidden-chars/DesignCraftHidden3.ttf")),
        (4, include_bytes!("../../../assets/fonts/hidden-chars/DesignCraftHidden4.ttf")),
    ];
    for (n, bytes) in hidden {
        add(&mut fonts, &format!("hidden{n}"), bytes);
        fonts.families.insert(FontFamily::Name(format!("hidden{n}").into()), vec![format!("hidden{n}")]);
    }
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "ui".into());
    fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "mono".into());
    fonts.families.insert(FontFamily::Name("semibold".into()), vec!["ui-semibold".into(), "ui".into()]);
    let pick = |script: &str| -> Vec<&designcraft_fonts::CraftFont> { craft.iter().filter(|f| f.scripts.contains(&script)).collect() };
    let mut japanese = pick("Jpan");
    // BIZ UDPGothic (the UI face) first, Regular before Bold; the semibold family prefers Bold.
    japanese.sort_by_key(|f| (f.family != "BIZ UDPGothic", f.style != "Regular"));
    let chinese = pick("Hans");
    let arabic = pick("Arab");
    let georgian = pick("Geor");
    // The manifest can add scripts without a special UI preference order (Hebrew, Devanagari,
    // ...). They still need installing: system fallback discovery skips scripts supplied here.
    let other: Vec<_> = craft.iter().filter(|f| !["Jpan", "Hans", "Arab", "Geor"].iter().any(|s| f.scripts.contains(s))).collect();
    let name = |f: &designcraft_fonts::CraftFont| format!("craft-{}-{}", f.family, f.style);
    for f in japanese.iter().chain(&chinese) {
        // CJK faces sit on the Latin baseline (see `baseline_tweak`).
        fonts.font_data.insert(name(f), Arc::new(FontData { tweak: baseline_tweak(f.bytes, 0), ..FontData::from_static(f.bytes) }));
    }
    for f in arabic.iter().chain(&georgian).chain(&other) {
        add(&mut fonts, &name(f), f.bytes);
    }
    // Han characters take the forms of the interface language: Chinese faces first for Chinese.
    let zh = matches!(cjk_script(lang), "Hans" | "Hant");
    for (family, stack) in fonts.families.iter_mut() {
        let bold = *family == FontFamily::Name("semibold".into());
        let mut ja = japanese.clone();
        if bold {
            ja.sort_by_key(|f| (f.family != "BIZ UDPGothic", f.style != "Bold"));
        }
        let (first, second) = if zh { (&chinese, &ja) } else { (&ja, &chinese) };
        stack.extend(first.iter().chain(second).chain(&arabic).chain(&georgian).chain(&other).map(|f| name(f)));
    }
    // A bold label keeps every icon/emoji glyph the regular one has: the semibold family ends
    // with the same last-resort faces, after the script faces.
    if let Some(stack) = fonts.families.get_mut(&FontFamily::Name("semibold".into())) {
        stack.extend(last_resort.iter().cloned());
    }
    // Arabic runs: the Arabic face first, so letters and spaces shape as one run. These families
    // keep every other family's fallbacks (the interface faces, the CJK, Arabic and Georgian
    // script faces, then egui's last-resort icon/emoji faces) so Latin, symbols and emoji inside
    // Arabic text are not tofu.
    for family in ["arabic", "arabic-semibold"] {
        let ui = if family == "arabic" { "ui" } else { "ui-semibold" };
        let stack = arabic
            .iter()
            .map(|f| name(f))
            .chain([ui.to_string(), "ui".to_string()])
            .chain(japanese.iter().chain(&chinese).chain(&georgian).chain(&other).map(|f| name(f)))
            .chain(last_resort.iter().cloned());
        let mut seen = std::collections::HashSet::new();
        fonts.families.insert(FontFamily::Name(family.into()), stack.filter(|n| seen.insert(n.clone())).collect());
    }
    // The bundled mono face supplies shortcut symbols such as ⇥ that the UI face lacks.
    for stack in fonts.families.values_mut() {
        if !stack.iter().any(|name| name == "mono") {
            stack.push("mono".into());
        }
    }
    fonts
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn apply(ctx: &egui::Context, t: &Tokens) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::NULL, *t));
    let text_styles: std::collections::BTreeMap<TextStyle, FontId> = [
        (TextStyle::Small, FontId::proportional(10.0)),
        (TextStyle::Body, FontId::proportional(11.0)),
        (TextStyle::Button, FontId::proportional(11.0)),
        (TextStyle::Heading, FontId::new(15.0, FontFamily::Name("semibold".into()))),
        (TextStyle::Monospace, FontId::monospace(11.5)),
    ]
    .into();
    let mut v = if t.dark { Visuals::dark() } else { Visuals::light() };
    let r = CornerRadius::same(t.radius);
    v.panel_fill = t.panel;
    v.window_fill = t.panel;
    v.extreme_bg_color = t.input;
    v.faint_bg_color = t.panel_darker;
    v.window_stroke = Stroke::new(1.0, t.divider);
    v.window_corner_radius = CornerRadius::same(4);
    v.menu_corner_radius = CornerRadius::same(4);
    v.selection.bg_fill = t.accent_strong;
    v.selection.stroke = Stroke::new(1.0, t.text_strong);
    v.hyperlink_color = t.accent;
    v.override_text_color = Some(t.text);
    // Each widget state's fills, radius and foreground; the borders follow below.
    for (widget, fill) in [
        (&mut v.widgets.noninteractive, t.panel),
        (&mut v.widgets.inactive, t.button),
        (&mut v.widgets.hovered, t.hover),
        (&mut v.widgets.active, t.tool_active),
        (&mut v.widgets.open, t.hover),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.corner_radius = r;
        widget.fg_stroke = Stroke::new(1.0, t.text);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, t.divider);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, t.field_border);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, t.field_border);
    v.widgets.active.bg_stroke = Stroke::new(1.0, t.field_border);
    // InDesign buttons are outline-only.
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_fill = t.input;
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(90) };
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.text_styles = text_styles.clone();
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(6.0, 2.0);
        s.spacing.interact_size = egui::vec2(20.0, 21.0);
        s.spacing.menu_margin = egui::Margin::same(4);
        s.animation_time = 0.06;
    });
}

impl Tokens {
    /// Tokens stored by [`apply`].
    pub fn get(ctx: &egui::Context) -> Tokens {
        ctx.data(|d| d.get_temp::<Tokens>(egui::Id::NULL)).unwrap_or_else(|| Tokens::for_brightness(Brightness::Dark))
    }
}

#[cfg(test)]
mod widget_visual_tests {
    use super::{Brightness, Tokens, apply};
    use egui::{Color32, CornerRadius, Stroke};

    /// The theme gives each of egui's widget states its token fill, the token radius and the text foreground, then
    /// its own borders, with the outline-only inactive button and input fill on top.
    #[test]
    fn each_widget_state_takes_its_token_fill_radius_and_foreground() {
        for brightness in [Brightness::Dark, Brightness::Light] {
            let t = Tokens::for_brightness(brightness);
            let ctx = egui::Context::default();
            apply(&ctx, &t);
            let w = ctx.global_style().visuals.widgets.clone();
            assert_eq!((w.noninteractive.bg_fill, w.noninteractive.weak_bg_fill), (t.panel, t.panel));
            assert_eq!((w.hovered.bg_fill, w.hovered.weak_bg_fill), (t.hover, t.hover));
            assert_eq!((w.active.bg_fill, w.active.weak_bg_fill), (t.tool_active, t.tool_active));
            assert_eq!((w.open.bg_fill, w.open.weak_bg_fill), (t.hover, t.hover));
            assert_eq!((w.inactive.bg_fill, w.inactive.weak_bg_fill), (t.input, Color32::TRANSPARENT));
            for state in [&w.noninteractive, &w.inactive, &w.hovered, &w.active, &w.open] {
                assert_eq!(state.corner_radius, CornerRadius::same(t.radius));
                assert_eq!(state.fg_stroke, Stroke::new(1.0, t.text));
            }
            assert_eq!(w.noninteractive.bg_stroke, Stroke::new(1.0, t.divider));
            assert_eq!(w.active.bg_stroke, Stroke::new(1.0, t.field_border));
        }
    }
}

#[cfg(test)]
mod japanese_font_tests {
    fn families() -> [egui::FontFamily; 3] {
        [egui::FontFamily::Proportional, egui::FontFamily::Monospace, egui::FontFamily::Name("semibold".into())]
    }

    fn ctx_with(craft: &'static [designcraft_fonts::CraftFont]) -> egui::Context {
        let ctx = egui::Context::default();
        ctx.set_fonts(super::font_definitions(craft, "ja"));
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        ctx
    }

    #[test]
    fn keyboard_shortcut_symbols_are_available_without_extra_fonts() {
        let defs = super::font_definitions(&[], "ja");
        assert_eq!(defs.families[&egui::FontFamily::Proportional][0], "ui");
        assert_eq!(defs.families[&egui::FontFamily::Name("semibold".into())][0], "ui-semibold");
        let ctx = ctx_with(&[]);
        ctx.fonts_mut(|fonts| {
            for family in families() {
                let font = egui::FontId::new(13.0, family);
                for ch in "⌃⌥⇧⌘⇥".chars() {
                    assert!(fonts.has_glyph(&font, ch), "missing {ch} in {font:?}");
                }
            }
        });
    }

    #[test]
    fn installed_script_fonts_precede_the_mono_fallback_without_craft_fonts() {
        let face = |family: &str, script| {
            super::SystemFont::new(script, family.into(), designcraft_fonts::testing::font_with(family, &['日', '｝']).unwrap(), 0)
        };
        let system = [face("DC Ja", "Jpan"), face("DC Hans", "Hans"), face("DC Arabic", "Arab"), face("DC Tamil", "Taml")];
        for (lang, preferred, other) in [("ja", "system-DC Ja", "system-DC Hans"), ("zh", "system-DC Hans", "system-DC Ja")] {
            let mut defs = super::font_definitions(&[], lang);
            super::add_system_fallbacks(&mut defs, &system, lang);
            for family in [
                egui::FontFamily::Proportional,
                egui::FontFamily::Name("semibold".into()),
                egui::FontFamily::Name("arabic".into()),
                egui::FontFamily::Name("arabic-semibold".into()),
            ] {
                let stack = &defs.families[&family];
                let at = |name: &str| stack.iter().position(|n| n == name).unwrap();
                assert!(at(preferred) < at(other), "{lang} {family:?}: {stack:?}");
                for name in [preferred, other, "system-DC Arabic", "system-DC Tamil"] {
                    assert!(at(name) < at("mono"), "{lang} {family:?}: {name} follows mono: {stack:?}");
                }
            }
            assert_eq!(defs.families[&egui::FontFamily::Monospace][0], "mono");
        }
    }

    /// A newly supplied script must remain usable without any matching installed system font.
    /// Previously craft's script coverage suppressed system discovery while these faces were
    /// omitted from the actual UI font definitions, so a Hebrew tab panicked on its first glyph.
    #[test]
    fn additional_craft_scripts_render_in_every_ui_family() {
        let bytes = Box::leak(designcraft_fonts::testing::font_with("DC extra scripts", &['ד', 'क']).unwrap().into_boxed_slice());
        let craft = Box::leak(
            vec![designcraft_fonts::CraftFont { family: "DC extra scripts", style: "Regular", scripts: &["Hebr", "Deva"], bytes }].into_boxed_slice(),
        );
        let ctx = ctx_with(craft);
        ctx.fonts_mut(|fonts| {
            for family in families().into_iter().chain([egui::FontFamily::Name("arabic".into()), egui::FontFamily::Name("arabic-semibold".into())]) {
                let font = egui::FontId::new(13.0, family);
                assert!(fonts.has_glyph(&font, 'ד') && fonts.has_glyph(&font, 'क'), "missing supplied script in {font:?}");
                let galley = fonts.layout_no_wrap("דक".into(), font, egui::Color32::WHITE);
                assert!(galley.size().x > 0.0 && galley.rect.is_finite());
            }
        });
    }

    #[test]
    fn japanese_ui_glyphs_are_available_in_every_family() {
        if designcraft_fonts::CRAFT_FONTS.is_empty() {
            eprintln!("skipped: built without craft-fonts (set CRAFT_FONTS_DIR to a checkout)");
            return;
        }
        let ctx = ctx_with(designcraft_fonts::CRAFT_FONTS);
        ctx.fonts_mut(|fonts| {
            for family in families() {
                let font = egui::FontId::new(13.0, family);
                // Real glyphs (no tofu) for every character.
                for ch in "日本語の文字縦書き横書き組み方向ルビ圏点".chars() {
                    assert!(fonts.has_glyph(&font, ch), "missing {ch} in {font:?}");
                }
            }
        });
        // The UI face is BIZ UDPGothic, ahead of the Mincho faces.
        let defs = super::font_definitions(designcraft_fonts::CRAFT_FONTS, "ja");
        let stack = &defs.families[&egui::FontFamily::Proportional];
        assert_eq!(stack.iter().find(|n| n.starts_with("craft-")).map(String::as_str), Some("craft-BIZ UDPGothic-Regular"));
    }

    /// Without craft-fonts, an installed Japanese face gives the interface its glyphs (here a
    /// synthetic stand-in, so the test doesn't depend on the machine's fonts).
    #[test]
    fn installed_fonts_give_japanese_glyphs_without_craft_fonts() {
        let bytes = designcraft_fonts::testing::font_with("DC UI Japanese", &['日', '本', '語']).unwrap();
        let system = [super::SystemFont::new("Jpan", "DC UI Japanese".into(), bytes, 0)];
        let mut defs = super::font_definitions(&[], "ja");
        super::add_system_fallbacks(&mut defs, &system, "ja");
        for family in families() {
            let stack = &defs.families[&family];
            let system_at = stack.iter().position(|n| n == "system-DC UI Japanese").unwrap();
            let mono_at = stack.iter().position(|n| n == "mono").unwrap();
            assert!(if family == egui::FontFamily::Monospace { mono_at < system_at } else { system_at < mono_at }, "{family:?}: {stack:?}");
        }
        let ctx = egui::Context::default();
        ctx.set_fonts(defs);
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        ctx.fonts_mut(|fonts| {
            let font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
            for ch in "日本語".chars() {
                assert!(fonts.has_glyph(&font, ch), "missing {ch}");
            }
        });
    }

    /// A fallback face with other line metrics lands on the UI face's baseline: egui puts a glyph
    /// at `ascent + (primary line height − its line height) / 2`, plus the tweak.
    #[test]
    fn fallback_faces_share_the_ui_baseline() {
        let ui = designcraft_fonts::line_metrics(super::UI_FONT, 0).unwrap();
        // A synthetic face with a taller ascent and a line gap (Hiragino-like proportions).
        let base = designcraft_fonts::testing::font_with("DC Tall", &['日']).unwrap();
        let tall = designcraft_fonts::testing::with_table_u16(base, b"hhea", 4, 1200u16).unwrap();
        let tall = designcraft_fonts::testing::with_table_u16(tall, b"hhea", 8, 500u16).unwrap();
        let face = designcraft_fonts::line_metrics(&tall, 0).unwrap();
        let tweak = super::baseline_tweak(&tall, 0);
        let em = |m: (f32, f32, f32, f32)| (m.1 / m.0, (m.1 - m.2 + m.3) / m.0);
        let ((ap, hp), (af, hf)) = (em(ui), em(face));
        let baseline = af + 0.5 * (hp - hf) + tweak.y_offset_factor;
        assert!((baseline - ap).abs() < 1e-4, "{baseline} vs {ap}");
        assert!(tweak.y_offset_factor.abs() > 0.01, "the synthetic face needs a shift: {}", tweak.y_offset_factor);
        // The UI face itself needs no shift.
        assert!(super::baseline_tweak(super::UI_FONT, 0).y_offset_factor.abs() < 1e-6);
    }

    /// Korean font names (the font menus show Korean families by their Hangul names) get glyphs
    /// from an installed Korean face, after the Japanese and Chinese ones.
    #[test]
    fn installed_korean_faces_give_hangul_glyphs() {
        let face = |family: &str, chars: &[char], script| {
            super::SystemFont::new(script, family.into(), designcraft_fonts::testing::font_with(family, chars).unwrap(), 0)
        };
        let system = [face("DC UI Korean", &['한', '글'], "Kore"), face("DC UI Japanese", &['日'], "Jpan")];
        let mut defs = super::font_definitions(&[], "ja");
        super::add_system_fallbacks(&mut defs, &system, "ja");
        let stack = &defs.families[&egui::FontFamily::Proportional];
        let at = |n: &str| stack.iter().position(|x| x == n).unwrap();
        assert!(at("system-DC UI Japanese") < at("system-DC UI Korean"));
        let ctx = egui::Context::default();
        ctx.set_fonts(defs);
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        ctx.fonts_mut(|fonts| {
            let font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
            assert!(fonts.has_glyph(&font, '한') && fonts.has_glyph(&font, '글'));
        });
    }

    /// Han characters take the interface language's forms: its script's installed face comes
    /// before the built-in CJK faces and the other scripts' faces.
    #[test]
    fn interface_language_orders_the_cjk_faces() {
        let face =
            |family: &str, script| super::SystemFont::new(script, family.into(), designcraft_fonts::testing::font_with(family, &['日']).unwrap(), 0);
        let system = [face("DC Ja", "Jpan"), face("DC Hans", "Hans"), face("DC Hant", "Hant"), face("DC Ko", "Kore")];
        for (lang, first) in [("ja", "DC Ja"), ("zh", "DC Hans"), ("zh-hant", "DC Hant"), ("ko", "DC Ko"), ("", "DC Ja")] {
            let mut defs = super::font_definitions(&[], lang);
            // Stand-in for a built-in CJK face (craft-fonts may be absent in this build).
            let stack = defs.families.entry(egui::FontFamily::Proportional).or_default();
            let at = stack.iter().position(|name| name == "mono").unwrap_or(stack.len());
            stack.insert(at, "craft-Stand-in".into());
            super::add_system_fallbacks(&mut defs, &system, lang);
            let stack = &defs.families[&egui::FontFamily::Proportional];
            let at = |n: &str| stack.iter().position(|x| x == n).unwrap();
            let first_at = at(&format!("system-{first}"));
            assert!(first_at < at("craft-Stand-in"), "{lang}: {stack:?}");
            for f in &system {
                let name = format!("system-{}", f.family);
                assert!(first_at <= at(&name), "{lang}: {stack:?}");
                // Another language shares the face's data instead of copying the font file.
                assert!(std::sync::Arc::ptr_eq(&defs.font_data[&name], &f.data), "{lang}: {name}");
            }
        }
    }

    /// Tamil, Devanagari and Thai text get glyphs from installed faces, found by family and
    /// checked for coverage, after the CJK faces. Synthetic fonts in a folder of their own stand
    /// in for the machine's.
    #[test]
    fn installed_faces_give_other_scripts_glyphs_after_the_cjk_faces() {
        let dir = std::env::temp_dir().join(format!("dc-ui-script-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fonts = [
            ("Noto Sans CJK JP", &['あ', '日'][..]),
            // Listed first for Tamil but without Tamil glyphs: passed over.
            ("Tamil Sangam MN", &['a'][..]),
            // One face for two scripts is added once.
            ("Nirmala UI", &['த', 'க', 'क'][..]),
            ("Noto Sans Thai", &['ก'][..]),
        ];
        for (i, (family, chars)) in fonts.iter().enumerate() {
            std::fs::write(dir.join(format!("font{i}.ttf")), designcraft_fonts::testing::font_with(family, chars).unwrap()).unwrap();
        }
        let db = designcraft_fonts::FontDb::with_font_dirs(vec![dir.clone()]);
        let system = super::installed_ui_fonts(&db, &[]);
        let _ = std::fs::remove_dir_all(&dir);
        let picked: Vec<(&str, &str)> = system.iter().map(|f| (f.script, f.family.as_str())).collect();
        assert_eq!(picked, [("Jpan", "Noto Sans CJK JP"), ("Taml", "Nirmala UI"), ("Thai", "Noto Sans Thai")]);

        let mut defs = super::font_definitions(&[], "ja");
        let stack = defs.families.entry(egui::FontFamily::Proportional).or_default();
        let at = stack.iter().position(|name| name == "mono").unwrap_or(stack.len());
        stack.insert(at, "craft-Stand-in".into());
        super::add_system_fallbacks(&mut defs, &system, "ja");
        let stack = &defs.families[&egui::FontFamily::Proportional];
        let at = |n: &str| stack.iter().position(|x| x == n).unwrap();
        assert!(at("system-Noto Sans CJK JP") < at("craft-Stand-in"), "{stack:?}");
        assert!(at("craft-Stand-in") < at("system-Nirmala UI") && at("system-Nirmala UI") < at("system-Noto Sans Thai"), "{stack:?}");
        defs.families.entry(egui::FontFamily::Proportional).or_default().retain(|n| n != "craft-Stand-in");
        let ctx = egui::Context::default();
        ctx.set_fonts(defs);
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        ctx.fonts_mut(|fonts| {
            let font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
            for ch in ['த', 'क', 'ก'] {
                assert!(fonts.has_glyph(&font, ch), "missing {ch}");
            }
        });
    }

    /// Installing the fonts again (each test's egui context does) shares an installed face's
    /// bytes instead of copying them: a copy per context took gigabytes over a test run.
    #[test]
    fn installing_the_ui_fonts_again_shares_the_installed_faces() {
        let dir = std::env::temp_dir().join(format!("dc-ui-shared-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("font.ttf"), designcraft_fonts::testing::font_with("Noto Sans CJK JP", &['あ', '日']).unwrap()).unwrap();
        let db = designcraft_fonts::FontDb::with_font_dirs(vec![dir.clone()]);
        let first = super::installed_ui_fonts(&db, &[]);
        let again = super::installed_ui_fonts(&db, &[]);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(first.len(), 1);
        assert_eq!(again.len(), 1);
        assert!(std::sync::Arc::ptr_eq(&first[0].data, &again[0].data), "the face's bytes are shared");
        // A context's fonts take the shared bytes too.
        let data_of = |system: &[super::SystemFont]| {
            let mut defs = super::font_definitions(&[], "ja");
            super::add_system_fallbacks(&mut defs, system, "ja");
            defs.font_data["system-Noto Sans CJK JP"].clone()
        };
        assert!(std::sync::Arc::ptr_eq(&data_of(&first), &data_of(&again)));
    }

    /// Discover Arabic from a controlled font directory, reject a named face without its
    /// glyphs, and keep letters and spaces together in the Arabic-specific families.
    #[test]
    fn installed_arabic_fonts_cover_every_ui_family_without_craft_fonts() {
        let dir = std::env::temp_dir().join(format!("dc-ui-arabic-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let chars = [' ', '\u{0627}', '\u{062e}', '\u{0645}'];
        for (i, (family, glyphs)) in [("Geeza Pro", &['a'][..]), ("Noto Sans Arabic", &chars[..])].iter().enumerate() {
            std::fs::write(dir.join(format!("font{i}.ttf")), designcraft_fonts::testing::font_with(family, glyphs).unwrap()).unwrap();
        }
        let db = designcraft_fonts::FontDb::with_font_dirs(vec![dir.clone()]);
        let system = super::installed_ui_fonts(&db, &[]);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(system.len(), 1);
        assert_eq!((system[0].script, system[0].family.as_str()), ("Arab", "Noto Sans Arabic"));
        for lang in ["ar", "en"] {
            let mut defs = super::font_definitions(&[], lang);
            super::add_system_fallbacks(&mut defs, &system, lang);
            for family in ["arabic", "arabic-semibold"] {
                assert_eq!(defs.families[&egui::FontFamily::Name(family.into())][0], "system-Noto Sans Arabic");
            }
            assert_eq!(defs.families[&egui::FontFamily::Proportional][0], "ui");
            assert_eq!(defs.families[&egui::FontFamily::Name("semibold".into())][0], "ui-semibold");
            let ctx = egui::Context::default();
            ctx.set_fonts(defs);
            let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
            output.textures_delta.clear();
            ctx.fonts_mut(|fonts| {
                for family in
                    families().into_iter().chain([egui::FontFamily::Name("arabic".into()), egui::FontFamily::Name("arabic-semibold".into())])
                {
                    let font = egui::FontId::new(13.0, family);
                    for ch in chars {
                        assert!(fonts.has_glyph(&font, ch), "missing {ch} in {font:?}");
                    }
                    let galley = fonts.layout_no_wrap("\u{0627}\u{062e} \u{0645}".into(), font, egui::Color32::WHITE);
                    assert!(galley.size().x > 0.0);
                }
            });
        }
    }

    /// One family can serve an earlier script and Arabic: its bytes stay shared, but Arabic
    /// still needs that face before Latin spaces in its dedicated shaping families.
    #[test]
    fn shared_system_face_keeps_arabic_shaping_priority() {
        let dir = std::env::temp_dir().join(format!("dc-ui-shared-arabic-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = designcraft_fonts::testing::font_with("Tahoma", &[' ', '\u{0e01}', '\u{0645}']).unwrap();
        std::fs::write(dir.join("shared.ttf"), bytes).unwrap();
        let db = designcraft_fonts::FontDb::with_font_dirs(vec![dir.clone()]);
        let system = super::installed_ui_fonts(&db, &[]);
        let craft = Box::leak(
            vec![designcraft_fonts::CraftFont {
                family: "Craft Arabic",
                style: "Regular",
                scripts: &["Arab"],
                bytes: Box::leak(designcraft_fonts::testing::font_with("Craft Arabic", &[' ', '\u{0645}']).unwrap().into_boxed_slice()),
            }]
            .into_boxed_slice(),
        );
        let with_craft = super::installed_ui_fonts(&db, craft);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(system.len(), 1, "one font allocation for both scripts");
        assert_eq!(system[0].script, "Thai", "the earlier script keeps its ordering");
        let mut defs = super::font_definitions(&[], "ar");
        super::add_system_fallbacks(&mut defs, &system, "ar");
        for family in ["arabic", "arabic-semibold"] {
            let stack = &defs.families[&egui::FontFamily::Name(family.into())];
            assert_eq!(stack[0], "system-Tahoma");
            assert_eq!(stack.iter().filter(|n| *n == "system-Tahoma").count(), 1);
        }
        assert!(std::sync::Arc::ptr_eq(&defs.font_data["system-Tahoma"], &system[0].data));
        assert_eq!(defs.families[&egui::FontFamily::Proportional][0], "ui");
        let mut defs = super::font_definitions(craft, "ar");
        super::add_system_fallbacks(&mut defs, &with_craft, "ar");
        for family in ["arabic", "arabic-semibold"] {
            assert_eq!(defs.families[&egui::FontFamily::Name(family.into())][0], "craft-Craft Arabic-Regular");
        }
    }

    #[test]
    fn ui_works_without_craft_fonts() {
        let ctx = ctx_with(&[]);
        ctx.fonts_mut(|fonts| {
            // (egui's has_glyph reports false for characters of the face that also supplies the
            // replacement glyph, as Source Sans Semibold does in the semibold stack.)
            let body = egui::FontId::new(13.0, egui::FontFamily::Proportional);
            assert!(fonts.has_glyphs(&body, "DesignCraft"));
            for family in families() {
                let font = egui::FontId::new(13.0, family);
                let galley = fonts.layout_no_wrap("日本語 DesignCraft".into(), font, egui::Color32::WHITE);
                assert!(galley.size().x > 0.0);
            }
        });
        // And the real installer works with whatever this build has.
        super::install_fonts(&egui::Context::default(), "ja");
    }
}

#[cfg(test)]
mod ukrainian_font_tests {
    #[test]
    fn every_catalog_cyrillic_glyph_exists_in_the_bundled_ui_fonts() {
        // Check the actual installed face data, without craft-fonts or system fonts.
        // egui's has_glyph can report false for the face providing its replacement glyph.
        let definitions = super::font_definitions(&[], "uk");
        let db = designcraft_fonts::FontDb::with_font_dirs(Vec::new());
        db.set_system_fallback(false);
        let characters: std::collections::HashSet<_> = crate::i18n::ukrainian_catalog()
            .iter()
            .flat_map(|text| text.chars())
            .chain("ҐґЄєІіЇї".chars())
            .filter(|c| matches!(*c, '\u{0400}'..='\u{052f}'))
            .collect();
        for (name, family, style) in
            [("ui", "Source Sans 3", "Regular"), ("ui-semibold", "Source Sans 3", "Semibold"), ("mono", "JetBrains Mono", "Regular")]
        {
            let data = definitions.font_data[name].bytes();
            let face = db.face(family, style);
            assert_eq!(face.data(), data, "configured UI face {name}");
            for character in &characters {
                assert_ne!(face.glyph_for(*character), 0, "missing {character} in {name}");
            }
        }
    }
}

#[cfg(test)]
mod russian_font_tests {
    #[test]
    fn every_catalog_cyrillic_glyph_exists_in_the_bundled_ui_fonts() {
        // Same check as for Ukrainian: the installed face data only, without craft-fonts or system fonts.
        let definitions = super::font_definitions(&[], "ru");
        let db = designcraft_fonts::FontDb::with_font_dirs(Vec::new());
        db.set_system_fallback(false);
        let characters: std::collections::HashSet<_> = crate::i18n::russian_catalog()
            .iter()
            .flat_map(|text| text.chars())
            .chain("АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдеёжзийклмнопрстуфхцчшщъыьэюя".chars())
            .filter(|c| matches!(*c, '\u{0400}'..='\u{052f}'))
            .collect();
        for (name, family, style) in
            [("ui", "Source Sans 3", "Regular"), ("ui-semibold", "Source Sans 3", "Semibold"), ("mono", "JetBrains Mono", "Regular")]
        {
            let data = definitions.font_data[name].bytes();
            let face = db.face(family, style);
            assert_eq!(face.data(), data, "configured UI face {name}");
            for character in &characters {
                assert_ne!(face.glyph_for(*character), 0, "missing {character} in {name}");
            }
        }
    }
}

#[cfg(test)]
mod readout_tests {
    use super::{Brightness, Tokens};

    fn luminance(c: egui::Color32) -> f32 {
        let lin = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }

    fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// The readout beside the cursor ("W: 3.13 cm" while drawing a frame) is InDesign's light
    /// grey box in every brightness, with text that stays readable on it; High Contrast keeps
    /// it black.
    #[test]
    fn the_cursor_readout_is_indesigns_light_grey_with_readable_text() {
        for b in [Brightness::Dark, Brightness::MediumDark, Brightness::MediumLight, Brightness::Light] {
            let t = Tokens::for_brightness(b);
            assert_eq!(t.readout_bg, egui::Color32::from_rgb(0xa8, 0xa8, 0xa8), "{b:?}");
            assert!(contrast(t.readout_text, t.readout_bg) >= 4.5, "{b:?}");
        }
        let hc = Tokens::for_brightness(Brightness::HighContrast);
        assert_eq!(hc.readout_bg, egui::Color32::BLACK);
        assert!(contrast(hc.readout_text, hc.readout_bg) >= 4.5);
    }
}
