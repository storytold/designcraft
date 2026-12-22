use super::face::FontFace;
#[cfg(not(target_arch = "wasm32"))]
use super::system::CatalogEntry;
use super::{Arc, MetadataProvider, StringId};

/// Characters kept of one decoded name: a name record can be 64 KB, and a font has many of them,
/// kept for every face (a real family or style name is far shorter).
const MAX_NAME_CHARS: usize = 256;

fn capped(name: impl std::fmt::Display) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    // Stops decoding at the cap: the name is never built in full.
    let mut room = MAX_NAME_CHARS;
    struct Cap<'a>(&'a mut String, &'a mut usize);
    impl std::fmt::Write for Cap<'_> {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            for c in s.chars() {
                if *self.1 == 0 {
                    return Err(std::fmt::Error);
                }
                *self.1 -= 1;
                self.0.push(c);
            }
            Ok(())
        }
    }
    let _ = write!(Cap(&mut out, &mut room), "{name}");
    out
}

pub(super) fn aliases(font: &skrifa::FontRef<'_>, ids: &[StringId]) -> Vec<String> {
    let mut names: Vec<String> =
        ids.iter().flat_map(|id| font.localized_strings(*id)).take(256).filter(|name| !name.chars().all(char::is_whitespace)).map(capped).collect();
    names.sort();
    names.dedup();
    names
}

pub(super) fn name(font: &skrifa::FontRef<'_>, ids: &[StringId]) -> Option<String> {
    ids.iter().find_map(|id| font.localized_strings(*id).english_or_first().map(capped).filter(|s| !s.is_empty()))
}

/// The legacy subfamily names (name ID 2) that also name a face whose typographic subfamily is
/// `style`: "Regular" names a "Roman" or "Book" face and "Italic" an "Oblique" one, but "Regular"
/// does not name "Medium". The legacy subfamily is one style in every language, and only its
/// English name can be read for weight and slant ("Gras" says nothing to English keywords), so
/// that record decides for its translations too. A record spelled as `style` always counts.
pub(super) fn legacy_style_aliases(font: &skrifa::FontRef<'_>, style: &str) -> Vec<String> {
    let same_traits = |legacy: &str| (style_weight(legacy) - style_weight(style)).abs() < 1.0 && style_italic(legacy) == style_italic(style);
    let same_style = name(font, &[StringId::SUBFAMILY_NAME]).is_some_and(|english| same_traits(&english));
    let style_norm = norm(style);
    aliases(font, &[StringId::SUBFAMILY_NAME]).into_iter().filter(|legacy| same_style || norm(legacy) == style_norm).collect()
}

/// Only discard legacy style aliases when comparable family names disagree.
/// Missing translations cannot establish that the name IDs describe different families.
pub(super) fn legacy_family_differs(font: &skrifa::FontRef<'_>) -> bool {
    let legacy: Vec<_> = font
        .localized_strings(StringId::FAMILY_NAME)
        .take(256)
        .map(|entry| (entry.language().map(str::to_owned), capped(entry)))
        .filter(|(_, value)| !value.trim().is_empty())
        .collect();
    for entry in font.localized_strings(StringId::TYPOGRAPHIC_FAMILY_NAME).take(256) {
        let value = capped(&entry);
        if value.trim().is_empty() {
            continue;
        }
        let mut comparable = legacy.iter().filter(|(language, _)| language.as_deref() == entry.language()).peekable();
        // Alternate records for this language may match, but a translation for a
        // different language cannot override a demonstrated family split here.
        if comparable.peek().is_some() && !comparable.any(|(_, legacy_value)| value.eq_ignore_ascii_case(legacy_value)) {
            return true;
        }
    }
    false
}

/// A face's family and style names (the default instance's style for a variable font).
/// Is a face of `family` and `style` among `faces`?
pub(super) fn has_face(faces: &[Arc<FontFace>], family: &str, style: &str) -> bool {
    faces.iter().any(|f| f.family.eq_ignore_ascii_case(family) && f.style.eq_ignore_ascii_case(style))
}

/// A face's WWS family and style names (name IDs 21 and 22), if it has a WWS family and it differs
/// from `family`/`style`.
pub(super) fn wws_names(f: &skrifa::FontRef<'_>, family: &str, style: &str) -> Option<(String, String)> {
    let wf = name(f, &[StringId::WWS_FAMILY_NAME])?;
    let ws = name(f, &[StringId::WWS_SUBFAMILY_NAME]).unwrap_or_else(|| "Regular".into());
    (!wf.eq_ignore_ascii_case(family) || !ws.eq_ignore_ascii_case(style)).then_some((wf, ws))
}

/// The family and style a face is known by: its typographic names, or its WWS names (if it has
/// them) when `by_wws`.
pub(super) fn known_as<'a>(family: &'a str, style: &'a str, wws: Option<&'a (String, String)>, by_wws: bool) -> Option<(&'a str, &'a str)> {
    if by_wws { wws.map(|w| (w.0.as_str(), w.1.as_str())) } else { Some((family, style)) }
}

/// Is `family` the WWS family name of `f`?
pub(super) fn has_wws_family(f: &FontFace, family: &str) -> bool {
    f.wws.as_ref().is_some_and(|w| w.0.eq_ignore_ascii_case(family))
}

/// Is `family` the typographic or the WWS family name of `c`?
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn in_catalog_family(c: &CatalogEntry, family: &str) -> bool {
    c.family.eq_ignore_ascii_case(family) || c.wws.as_ref().is_some_and(|w| w.0.eq_ignore_ascii_case(family))
}

pub(super) fn face_names(f: &skrifa::FontRef<'_>) -> Option<(String, String)> {
    let family = name(f, &[StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME])?;
    let style = name(f, &[StringId::TYPOGRAPHIC_SUBFAMILY_NAME, StringId::SUBFAMILY_NAME]).unwrap_or_else(|| "Regular".into());
    Some((family, style))
}

/// `family` without what layout apps add to a family name, if it has any: InDesign's `$ID/`
/// prefix (`$ID/Arial` → `Arial`) and the font-format suffix appended when a family is installed
/// in several formats (`Minion Pro (OTF)` → `Minion Pro`).
fn plain_family(family: &str) -> Option<&str> {
    let unprefixed = family.trim_start().strip_prefix("$ID/").map(str::trim).filter(|f| !f.is_empty());
    without_format_suffix(unprefixed.unwrap_or(family)).or(unprefixed)
}

/// `family` without the font-format suffix layout apps append when a family is installed in
/// several formats (`Minion Pro (OTF)` → `Minion Pro`), if it has one.
fn without_format_suffix(family: &str) -> Option<&str> {
    const FORMATS: [&str; 5] = ["OTF", "TT", "TTF", "TTC", "T1"];
    let (base, suffix) = family.trim_end().strip_suffix(')')?.rsplit_once('(')?;
    let base = base.trim_end();
    (!base.is_empty() && FORMATS.iter().any(|f| f.eq_ignore_ascii_case(suffix.trim()))).then_some(base)
}

/// The names `family` is looked up under when no font has it as written: without surrounding
/// spaces, then without an `$ID/` prefix or a format suffix (see [`plain_family`]).
pub(super) fn alternate_names(family: &str) -> impl Iterator<Item = &str> {
    let trimmed = family.trim();
    (trimmed != family && !trimmed.is_empty()).then_some(trimmed).into_iter().chain(plain_family(trimmed))
}

/// The named style part of a style with axis settings (`Bold {wght:650}` → `Bold`).
pub fn base_style(style: &str) -> &str {
    style.split('{').next().unwrap_or(style).trim()
}

/// InDesign's name for a variable font at an optical size it set (`Optical Size-37.860 ExtraBold`)
/// as a named style with that axis value (`ExtraBold {opsz:37.86}`); `None` for any other style.
pub fn indesign_optical_size(style: &str) -> Option<String> {
    let rest = style.trim().strip_prefix("Optical Size-")?;
    let (size, base) = rest.split_once(' ').unwrap_or((rest, ""));
    let size: f32 = size.parse().ok().filter(|v: &f32| v.is_finite() && *v > 0.0)?;
    let base = if base.trim().is_empty() { "Regular" } else { base.trim() };
    Some(format!("{base} {{opsz:{size}}}"))
}

/// Do two style names name the same face? Spacing, punctuation and case don't count, as when a face
/// is looked up (InDesign documents can carry `Regular ` with a trailing space).
pub fn same_style(a: &str, b: &str) -> bool {
    norm(a) == norm(b)
}

pub(super) fn norm(s: &str) -> String {
    norm_chars(s).collect()
}

pub(super) fn norm_chars(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase)
}

/// Weight implied by a style name.
pub(super) fn style_weight(style: &str) -> f32 {
    let s = norm(style);
    const TABLE: &[(&str, f32)] = &[
        ("extralight", 200.0),
        ("ultralight", 200.0),
        ("semibold", 600.0),
        ("demibold", 600.0),
        ("extrabold", 800.0),
        ("ultrabold", 800.0),
        ("hairline", 100.0),
        ("thin", 100.0),
        ("light", 300.0),
        ("medium", 500.0),
        ("bold", 700.0),
        ("black", 900.0),
        ("heavy", 900.0),
    ];
    TABLE.iter().find(|(k, _)| s.contains(k)).map(|(_, w)| *w).unwrap_or(400.0)
}

pub(super) fn style_italic(style: &str) -> bool {
    let s = norm(style);
    s.contains("italic") || s.contains("oblique") || s == "it"
}

#[cfg(test)]
mod tests {
    #[test]
    fn decoded_names_are_capped() {
        assert_eq!(super::capped("Arial"), "Arial");
        let long = "é".repeat(10_000);
        assert_eq!(super::capped(&long).chars().count(), super::MAX_NAME_CHARS);
    }
}
