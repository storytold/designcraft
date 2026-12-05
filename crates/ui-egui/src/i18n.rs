//! Interface language (Preferences › General › Interface Language): translations of menu titles,
//! the most used menu items and panel names. Untranslated strings stay English. The translations
//! are our own.

use std::{collections::HashMap, sync::OnceLock};

mod table;

use table::TABLE;

mod ar;
mod cs;
mod de;
mod fr;
mod hu;
mod it;
mod ja;
mod ka;
mod lo;
mod pl;
mod pt_br;
mod ru;
mod sv;
mod uk;

/// Supported interface languages: (code, name in that language).
pub const LANGUAGES: &[(&str, &str)] = &[
    ("", "English"),
    ("de", "Deutsch"),
    ("fr", "Français"),
    ("es", "Español"),
    ("ja", "日本語"),
    ("zh", "简体中文"),
    ("ar", "العربية"),
    ("pt-br", "Português (Brasil)"),
    ("it", "Italiano"),
    ("uk", "Українська"),
    ("ru", "Русский"),
    ("cs", "Čeština"),
    ("pl", "Polski"),
    ("ka", "ქართული"),
    ("lo", "ພາສາລາວ"),
    ("hu", "Magyar"),
    ("sv", "Svenska"),
];

/// The interface languages in the order the Preferences picker lists them: English first (the
/// source language), then the rest by their own name with accents folded, so Čeština sits under
/// C. Names in other scripts follow the Latin ones in code point order: Cyrillic, Arabic,
/// Georgian, then the CJK languages.
pub fn picker_languages() -> Vec<(&'static str, &'static str)> {
    let mut rest: Vec<(&str, &str)> = LANGUAGES.iter().copied().filter(|(code, _)| !code.is_empty()).collect();
    rest.sort_by_cached_key(|(_, name)| name_sort_key(name));
    std::iter::once(LANGUAGES[0]).chain(rest).collect()
}

/// Interface direction; independent of document binding and paragraph direction.
pub fn is_rtl(lang: &str) -> bool {
    lang == "ar"
}

/// A Japanese, Chinese or Korean interface language (`zh-tw` included): CJK features are shown by
/// default (see [`crate::cjk_features`]).
pub fn is_cjk(lang: &str) -> bool {
    matches!(lang.split('-').next(), Some("ja" | "zh" | "ko"))
}

fn column(lang: &str) -> Option<usize> {
    match lang {
        "de" => Some(0),
        "fr" => Some(1),
        "es" => Some(2),
        "ja" => Some(3),
        "zh" => Some(4),
        _ => None,
    }
}

/// `s` in `lang` (English, or the string itself, when there's no translation).
pub fn tr<'a>(lang: &str, s: &'a str) -> &'a str {
    static GERMAN: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    static JAPANESE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    static TRANSLATIONS: OnceLock<HashMap<&'static str, [&'static str; 5]>> = OnceLock::new();
    static ARABIC: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    static UKRAINIAN: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    static PORTUGUESE_BR: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    static ITALIAN: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    static GEORGIAN: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    static LAO: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    let text = lookup(lang, s);
    // An empty row is a translation nobody has written yet.
    if text.trim().is_empty() { s } else { text }
}

include!(concat!(env!("OUT_DIR"), "/craft_i18n.rs"));

/// Effective Swedish catalog combining optional `craft-i18n` catalogs (`CRAFT_I18N_DIR`) with
/// the app-local Swedish tables:
/// 1. DesignCraft's canonical Swedish rows (`locales/sv/designcraft.tsv`),
/// 2. App-local `sv::TABLE` / `sv::CONTEXT` (keeping DesignCraft-specific wording over generic
///    shared rows until full cutover),
/// 3. Shared Craft Swedish rows (`locales/sv/common.tsv`).
struct SwedishCatalog {
    app: Option<(craft_i18n::I18n, craft_i18n::Lang)>,
    local: HashMap<&'static str, &'static str>,
    shared: Option<(craft_i18n::I18n, craft_i18n::Lang)>,
}

impl SwedishCatalog {
    fn new(app_embedded: &'static craft_i18n::Embedded, shared_embedded: &'static craft_i18n::Embedded) -> Self {
        let load = |embedded: &'static craft_i18n::Embedded| -> Option<(craft_i18n::I18n, craft_i18n::Lang)> {
            if embedded.is_empty() {
                return None;
            }
            let (i18n, problems) = craft_i18n::I18n::new(embedded, &["sv"]);
            for problem in problems {
                log::warn!("interface catalogs: {problem}");
            }
            let lang = i18n.from_code("sv")?;
            Some((i18n, lang))
        };
        Self { app: load(app_embedded), local: sv::TABLE.iter().copied().collect(), shared: load(shared_embedded) }
    }

    fn get<'a>(&'a self, s: &'a str) -> Option<&'a str> {
        let non_empty = |text: &&str| !text.trim().is_empty();
        if let Some((i18n, lang)) = &self.app
            && let Some(text) = i18n.get(*lang, "", s).filter(non_empty)
        {
            return Some(text);
        }
        if let Some(text) = self.local.get(s).copied().filter(non_empty) {
            return Some(text);
        }
        if let Some((i18n, lang)) = &self.shared
            && let Some(text) = i18n.get(*lang, "", s).filter(non_empty)
        {
            return Some(text);
        }
        None
    }

    fn get_context<'a>(&'a self, s: &'a str, context: &str) -> Option<&'a str> {
        if context.is_empty() {
            return self.get(s);
        }
        let non_empty = |text: &&str| !text.trim().is_empty();
        if let Some((i18n, lang)) = &self.app
            && let Some(text) = i18n.get(*lang, context, s).filter(non_empty)
        {
            return Some(text);
        }
        if let Some(text) = sv::CONTEXT.iter().find(|(key, scope, _)| *key == s && *scope == context).map(|(_, _, text)| *text).filter(non_empty) {
            return Some(text);
        }
        if let Some((i18n, lang)) = &self.shared
            && let Some(text) = i18n.get(*lang, context, s).filter(non_empty)
        {
            return Some(text);
        }
        None
    }

    #[cfg(test)]
    fn has(&self, s: &str) -> bool {
        self.get(s).is_some()
    }

    #[cfg(test)]
    fn app_override<'a>(&'a self, context: &str, s: &'a str) -> Option<&'a str> {
        let (i18n, lang) = self.app.as_ref()?;
        i18n.get(*lang, context, s).filter(|text| !text.trim().is_empty())
    }
}

fn swedish_catalog() -> &'static SwedishCatalog {
    static SWEDISH: OnceLock<SwedishCatalog> = OnceLock::new();
    SWEDISH.get_or_init(|| SwedishCatalog::new(CRAFT_I18N_SV_APP, CRAFT_I18N_SV_SHARED))
}

/// Looks up a label in lazily cached language tables, using the shared table where supported.
/// Unknown languages and missing keys keep the source text; `tr` also handles blank entries.
fn lookup<'a>(lang: &str, s: &'a str) -> &'a str {
    static GERMAN: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static JAPANESE: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static TRANSLATIONS: OnceLock<HashMap<&str, [&str; 5]>> = OnceLock::new();
    static ARABIC: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static UKRAINIAN: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static PORTUGUESE_BR: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static ITALIAN: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static POLISH: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static RUSSIAN: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static CZECH: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static FRENCH: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static GEORGIAN: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static HUNGARIAN: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    if lang == "hu" {
        return HUNGARIAN.get_or_init(|| hu::TABLE.iter().copied().collect()).get(s).copied().unwrap_or(s);
    }
    if lang == "ar" {
        return ARABIC.get_or_init(|| ar::TABLE.iter().copied().collect()).get(s).copied().unwrap_or(s);
    }
    // The German and Japanese tables cover the whole interface; the shared table's German and Japanese
    // columns are the fallback for keys added there after them.
    if lang == "de"
        && let Some(text) = GERMAN.get_or_init(|| de::TABLE.iter().copied().collect()).get(s).copied().filter(|text| !text.trim().is_empty())
    {
        return text;
    }
    if lang == "ja"
        && let Some(text) = JAPANESE.get_or_init(|| ja::TABLE.iter().copied().collect()).get(s).copied().filter(|text| !text.trim().is_empty())
    {
        return text;
    }
    // `fr::TABLE` holds the strings the shared table has no row for.
    if lang == "fr"
        && let Some(text) = FRENCH.get_or_init(|| fr::TABLE.iter().copied().collect()).get(s).copied().filter(|text| !text.trim().is_empty())
    {
        return text;
    }
    if lang == "pt-br" {
        return PORTUGUESE_BR.get_or_init(|| pt_br::TABLE.iter().copied().collect()).get(s).copied().unwrap_or(s);
    }
    if lang == "it" {
        return ITALIAN.get_or_init(|| it::TABLE.iter().copied().collect()).get(s).copied().unwrap_or(s);
    }
    if lang == "pl" {
        return POLISH.get_or_init(|| pl::TABLE.iter().copied().collect()).get(s).copied().unwrap_or(s);
    }
    if lang == "ka" {
        return GEORGIAN.get_or_init(|| ka::TABLE.iter().copied().collect()).get(s).copied().unwrap_or(s);
    }
    if lang == "lo" {
        return LAO.get_or_init(|| lo::TABLE.iter().copied().collect()).get(s).copied().unwrap_or(s);
    if lang == "sv" {
        return swedish_catalog().get(s).unwrap_or(s);
    }
    if lang == "uk" {
        return UKRAINIAN.get_or_init(|| uk::TABLE.iter().copied().collect()).get(s).copied().unwrap_or(s);
    }
    if lang == "ru" {
        return RUSSIAN.get_or_init(|| ru::TABLE.iter().copied().collect()).get(s).copied().unwrap_or(s);
    }
    if lang == "cs" {
        return CZECH.get_or_init(|| cs::TABLE.iter().copied().collect()).get(s).copied().unwrap_or(s);
    }
    let Some(c) = column(lang) else { return s };
    TRANSLATIONS.get_or_init(|| TABLE.iter().copied().collect()).get(s).and_then(|row| row.get(c)).copied().unwrap_or(s)
}

/// Context-sensitive captions in the shared table's languages (columns as in [`TABLE`]).
const CONTEXT: &[(&str, &str, [&str; 5])] = &[
    // A count of columns or rows, unlike the numbering field's "Number:".
    ("Number:", "count", ["Anzahl:", "Nombre :", "Número:", "数:", "数量："]),
];

/// Context-sensitive UI captions; unsupported contexts keep the shared translation.
pub fn tr_context<'a>(lang: &str, s: &'a str, context: &str) -> &'a str {
    if lang == "sv" {
        return swedish_catalog().get_context(s, context).unwrap_or_else(|| tr(lang, s));
    }
    let contexts = match lang {
        "hu" => hu::CONTEXT,
        "uk" => uk::CONTEXT,
        "ru" => ru::CONTEXT,
        "cs" => cs::CONTEXT,
        "pl" => pl::CONTEXT,
        "ja" => ja::CONTEXT,
        "ar" => ar::CONTEXT,
        _ => &[],
    };
    let written = |text: &&str| !text.trim().is_empty();
    if let Some(text) = contexts.iter().find(|(key, scope, _)| *key == s && *scope == context).map(|(_, _, text)| *text).filter(written) {
        return text;
    }
    if let Some(c) = column(lang)
        && let Some(text) =
            CONTEXT.iter().find(|(key, scope, _)| *key == s && *scope == context).and_then(|(_, _, row)| row.get(c)).copied().filter(written)
    {
        return text;
    }
    tr(lang, s)
}

#[cfg(test)]
pub(crate) fn ukrainian_catalog() -> Vec<&'static str> {
    uk::TABLE.iter().map(|(_, text)| *text).chain(uk::CONTEXT.iter().map(|(_, _, text)| *text)).collect()
}

#[cfg(test)]
pub(crate) fn russian_catalog() -> Vec<&'static str> {
    ru::TABLE.iter().map(|(_, text)| *text).chain(ru::CONTEXT.iter().map(|(_, _, text)| *text)).collect()
}

/// Whether the effective Swedish catalog (shared `craft-i18n` + app-local fallback) has an entry
/// for `s` (many Swedish labels read like the English ones).
#[cfg(test)]
pub(crate) fn swedish_has(s: &str) -> bool {
    swedish_catalog().has(s)
}

/// Ukrainian, Russian, Polish and Georgian put the category before the value in count captions
/// ("сторінок: 5", "страниц: 5", "Strony: 5", "გვერდი: 5"): every number stays grammatical in the
/// languages with several plural forms, and Georgian nouns stay singular after numerals. Other
/// languages keep the existing value-first caption.
pub fn category_first(lang: &str) -> bool {
    matches!(lang, "uk" | "ru" | "pl" | "ka")
}

/// Swedish singular for a count of one, where it differs from the catalog's plural ("1 sida",
/// "5 sidor"); "fel", "objekt" and "lager" read the same either way.
fn swedish_singular(noun: &str) -> Option<&'static str> {
    match noun {
        "pages" => Some("sida"),
        "stories" => Some("artikel"),
        "warnings" => Some("varning"),
        _ => None,
    }
}

/// Caption for a counted category, e.g. `count_label("ru", "pages", 5)` is "страниц: 5". Czech
/// picks the plural form for the count (1, 2–4, other); Swedish the singular for one.
pub fn count_label(lang: &str, noun: &str, count: usize) -> String {
    if category_first(lang) {
        return format!("{}: {count}", tr(lang, noun));
    }
    if lang == "sv"
        && count == 1
        && let Some(one) = swedish_singular(noun)
    {
        return format!("{count} {one}");
    }
    if lang == "cs"
        && let Some((_, [one, few, other])) = cs::PLURALS.iter().find(|(key, _)| *key == noun)
    {
        let form = match count {
            1 => one,
            2..=4 => few,
            _ => other,
        };
        if !form.trim().is_empty() {
            return format!("{count} {form}");
        }
    }
    format!("{count} {}", tr(lang, noun))
}

/// Localize reserved built-in style names only; user-defined names are document data.
pub fn style_name<'a>(lang: &str, name: &'a str) -> &'a str {
    match name {
        designcraft_doc::NO_PARA_STYLE | designcraft_doc::BASIC_PARAGRAPH | designcraft_doc::NO_CHAR_STYLE => tr(lang, name),
        _ => name,
    }
}

/// Built-in workspace captions; custom workspace names remain unchanged.
pub fn workspace_name<'a>(lang: &str, name: &'a str) -> &'a str {
    match name {
        "Essentials"
        | "Essentials Classic"
        | "Advanced"
        | "Book"
        | "Digital Publishing"
        | "Interactive for PDF"
        | "Printing and Proofing"
        | "Typography" => tr(lang, name),
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_lookup_preserves_every_translation_across_language_switches() {
        for (key, translations) in TABLE {
            for (lang, expected) in ["de", "fr", "es", "ja", "zh"].into_iter().zip(translations) {
                // `de::TABLE` and `ja::TABLE` translate the whole interface and win over the shared columns.
                if lang != "de" && lang != "ja" {
                    assert_eq!(tr(lang, key), *expected, "{lang}: {key}");
                }
            }
            assert_eq!(tr("", key), *key);
        }
        for (key, expected) in de::TABLE {
            assert_eq!(tr("de", key), *expected, "de: {key}");
        }
        for (key, expected) in ar::TABLE {
            assert_eq!(tr("ar", key), *expected, "ar: {key}");
        }
        for (key, expected) in pt_br::TABLE {
            assert_eq!(tr("pt-br", key), *expected, "pt-br: {key}");
        }
        for (key, expected) in it::TABLE {
            assert_eq!(tr("it", key), *expected, "it: {key}");
        }
        for (key, expected) in uk::TABLE {
            assert_eq!(tr("uk", key), *expected, "uk: {key}");
        }
        for (key, expected) in ka::TABLE {
            assert_eq!(tr("ka", key), *expected, "ka: {key}");
        }
        let unknown = String::from("A user-defined untranslated label");
        for lang in ["uk", "ar", "pt-br", "it", "ka", "lo", "zh", "ja", "de", "fr", "es", "", "unknown"] {
            assert!(std::ptr::eq(tr(lang, &unknown), unknown.as_str()));
        }
    }
mod tests;

#[cfg(test)]
mod swedish_tests {
    use super::*;

    #[test]
    fn lao_catalog_covers_existing_keys_and_preserves_placeholders() {
        let catalog: std::collections::HashMap<_, _> = lo::TABLE.iter().copied().collect();
        assert_eq!(catalog.len(), lo::TABLE.len(), "duplicate Lao keys");
        
        // ລວມເອົາ Key ຈາກທຸກພາສາທີ່ມີໃນລະບົບ (ບໍ່ໃຫ້ຕົກຫຼົ່ນ)
        let mut keys = std::collections::HashSet::new();
        keys.extend(TABLE.iter().map(|(key, _)| *key));
        keys.extend(ar::TABLE.iter().map(|(key, _)| *key));
        keys.extend(de::TABLE.iter().map(|(key, _)| *key));
        keys.extend(es::TABLE.iter().map(|(key, _)| *key));
        keys.extend(fr::TABLE.iter().map(|(key, _)| *key));
        keys.extend(it::TABLE.iter().map(|(key, _)| *key));
        keys.extend(ja::TABLE.iter().map(|(key, _)| *key));
        keys.extend(ka::TABLE.iter().map(|(key, _)| *key));
        keys.extend(pt_br::TABLE.iter().map(|(key, _)| *key));
        keys.extend(uk::TABLE.iter().map(|(key, _|| *key));

        // ກວດສອບ Stale keys
        let stale: Vec<_> = catalog.keys().filter(|k| !keys.contains(*k)).collect();
        assert!(stale.is_empty(), "Lao entries for unknown keys: {stale:?}");

        // [ເພີ່ມໃใหม่ຕາມທີ່ Reviewer ขอ] ກວດສອບວ່າ Source keys ຫຼັກທັງໝົດ ຕ້ອງມີຢູ່ໃນ lo::TABLE (ປ້ອງກັນການ Fallback ເປັນອັງກິດ)
        for (key, _) in TABLE {
            assert!(catalog.contains_key(key), "missing Lao translation for: {key}");
        }

        let placeholders = |s: &str| {
            s.split('{')
                .skip(1)
                .filter_map(|part| part.split_once('}'))
                .map(|(name, _)| name.to_owned())
                .collect::<Vec<_>>()
        };

        for (key, translation) in lo::TABLE {
            assert!(!translation.trim().is_empty(), "empty {key}");
            let mut source = placeholders(key);
            let mut translated = placeholders(translation);
            source.sort();
            translated.sort();
            assert_eq!(source, translated, "placeholders: {key}");
        }
        
        assert_eq!(tr("lo", "File"), "ໄຟລ໌");
        assert_eq!(tr("lo", "Edit"), "ແກ້ໄຂ");
        assert!(!is_rtl("lo"));
    }

    #[test]
    fn georgian_catalog_preserves_placeholders_and_counts() {
        let catalog: HashMap<_, _> = ka::TABLE.iter().copied().collect();
        assert_eq!(catalog.len(), ka::TABLE.len(), "duplicate Georgian keys");
    fn swedish_catalog_preserves_placeholders_and_ellipses() {
        let catalog: HashMap<_, _> = sv::TABLE.iter().copied().collect();
        assert_eq!(catalog.len(), sv::TABLE.len(), "duplicate Swedish keys");
        let local_only = SwedishCatalog::new(&[], &[]);
        let placeholders = |s: &str| {
            s.split('{').skip(1).filter_map(|part| part.split_once('}').map(|(name, _)| name.to_owned())).collect::<std::collections::BTreeSet<_>>()
        };
        for (key, translation) in sv::TABLE {
            assert!(!translation.trim().is_empty(), "empty {key}");
            assert_eq!(placeholders(key), placeholders(translation), "placeholders: {key}");
            assert_eq!(key.ends_with('…'), translation.ends_with('…'), "ellipsis: {key}");
            assert_eq!(local_only.get(key), Some(*translation), "sv: {key}");
        }
        let contexts: std::collections::HashSet<_> = sv::CONTEXT.iter().map(|(key, scope, _)| (*key, *scope)).collect();
        assert_eq!(contexts.len(), sv::CONTEXT.len(), "duplicate Swedish context keys");
        for (key, context, expected) in sv::CONTEXT {
            assert_eq!(placeholders(key), placeholders(expected), "placeholders: {key} ({context})");
            assert_eq!(local_only.get_context(key, context), Some(*expected), "sv {context}: {key}");
        }
        assert_eq!(tr("sv", "File"), "Arkiv");
        assert_eq!(tr("sv", "Save As…"), "Spara som…");
        assert_eq!(tr("sv", "Unknown label"), "Unknown label");
        assert!(!is_rtl("sv"));
        assert_eq!(count_label("sv", "pages", 5), "5 sidor");
        assert_eq!(count_label("sv", "pages", 1), "1 sida");
        assert_eq!(count_label("sv", "warnings", 1), "1 varning");
        assert_eq!(count_label("sv", "errors", 1), "1 fel");
    }

    #[test]
    fn swedish_effective_catalog_reads_craft_i18n_and_keeps_local_and_english_fallbacks() {
        const APP_TSV: &str = "\tAdjust Layout…\tAnpassa layout…\n\tFile\tArkiv (app)\nmenu\tColumns\tKolumner (app)\n";
        const SHARED_TSV: &str = "\tType\tTyp\n\tShared Only Label\tDelad etikett\nmenu\tShared Context\tDelad kontext\n";
        static APP_EMBEDDED: &[(&str, &str, &str)] = &[("sv", "", APP_TSV)];
        static SHARED_EMBEDDED: &[(&str, &str, &str)] = &[("sv", SHARED_TSV, "")];

        let catalog = SwedishCatalog::new(APP_EMBEDDED, SHARED_EMBEDDED);
        // App-catalog-only row from craft-i18n is found by both lookup and `has`.
        assert_eq!(catalog.get("Adjust Layout…"), Some("Anpassa layout…"));
        assert!(catalog.has("Adjust Layout…"));
        // DesignCraft's craft-i18n app row wins over the app-local table.
        assert_eq!(catalog.get("File"), Some("Arkiv (app)"));
        // App-local DesignCraft wording beats a conflicting generic shared `common.tsv` row.
        assert_eq!(catalog.get("Type"), Some("Text"));
        assert!(catalog.has("Type"));
        // Keys absent from both app catalog and local table fall back to shared `common.tsv`.
        assert_eq!(catalog.get("Shared Only Label"), Some("Delad etikett"));
        assert!(catalog.has("Shared Only Label"));
        // Keys absent from every catalog report none/false (UI falls back to English).
        assert_eq!(catalog.get("Untranslated Swedish Label"), None);
        assert!(!catalog.has("Untranslated Swedish Label"));
        // Context lookup follows app -> local -> shared, and empty context delegates to plain lookup.
        assert_eq!(catalog.get_context("Columns", "menu"), Some("Kolumner (app)"));
        assert_eq!(catalog.get_context("Columns", "table"), Some("Kolumner"));
        assert_eq!(catalog.get_context("Shared Context", "menu"), Some("Delad kontext"));
        assert_eq!(catalog.get_context("Shared Context", "unknown"), None);
        assert_eq!(catalog.get_context("Type", ""), Some("Text"));
    }
}

/// `name` lowercased with the Latin accents that occur in language names folded away, so a
/// byte-wise sort reads alphabetically. Other scripts are left as they are.
fn name_sort_key(name: &str) -> String {
    name.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' => 'c',
            'è'..='ë' | 'ē' | 'ě' | 'ę' | 'ế' | 'ệ' => 'e',
            'ì'..='ï' | 'ī' => 'i',
            'ñ' | 'ń' | 'ň' => 'n',
            'ò'..='ö' | 'ø' | 'ő' => 'o',
            'ś' | 'š' => 's',
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod picker_order_tests {
    use super::*;

    #[test]
    fn picker_lists_english_first_then_names_alphabetically() {
        let order = picker_languages();
        assert_eq!(order.first(), Some(&("", "English")));
        assert_eq!(order.len(), LANGUAGES.len());
        let keys: Vec<String> = order[1..].iter().map(|(_, name)| name_sort_key(name)).collect();
        assert!(keys.windows(2).all(|w| w[0] <= w[1]), "{keys:?}");
        let pos = |code: &str| order.iter().position(|(c, _)| *c == code).unwrap_or(usize::MAX);
        assert!(pos("cs") < pos("de"), "Čeština sorts under C");
        assert!(pos("pl") < pos("ru"), "Latin names come before Cyrillic");
        assert!(pos("ru") < pos("ja"), "Cyrillic names come before CJK");
    }
}
