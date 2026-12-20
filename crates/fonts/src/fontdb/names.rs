use super::entries::Technology;
use super::face::FontFace;
use super::{Arc, MetadataProvider, StringId};
#[cfg(not(target_arch = "wasm32"))]
use craft_font_catalog::FaceInfo;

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

/// Is a face of `family` and `style` with PostScript name `postscript` among `faces`? Two faces of
/// one family and style with different PostScript names are two fonts (a TrueType and a CFF
/// copy of a family), both kept; the PostScript name doesn't count when either has none.
pub(super) fn has_face(faces: &[Arc<FontFace>], family: &str, style: &str, postscript: Option<&str>) -> bool {
    faces
        .iter()
        .any(|f| f.family.eq_ignore_ascii_case(family) && f.style.eq_ignore_ascii_case(style) && same_postscript(f.postscript_name(), postscript))
}

/// Are `a` and `b` one face, as [`has_face`] tells them apart?
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn same_face(a: &FontFace, b: &FontFace) -> bool {
    a.family.eq_ignore_ascii_case(&b.family) && a.style.eq_ignore_ascii_case(&b.style) && same_postscript(a.postscript_name(), b.postscript_name())
}

fn same_postscript(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => true,
    }
}

/// The PostScript name face `index` of `data` will have as a [`FontFace`] (see
/// [`FontFace::postscript_name`]): none for an instance of a variable font (`coords` set).
pub(super) fn file_postscript_name(data: &[u8], index: u32, coords: &[([u8; 4], f32)]) -> Option<String> {
    if !coords.is_empty() {
        return None;
    }
    name(&skrifa::FontRef::from_index(data, index).ok()?, &[StringId::POSTSCRIPT_NAME])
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
pub(super) fn known_as<'a>(family: &'a str, style: &'a str, wws: Option<(&'a str, &'a str)>, by_wws: bool) -> Option<(&'a str, &'a str)> {
    if by_wws { wws } else { Some((family, style)) }
}

/// A loaded face's WWS family and style, as [`known_as`] takes them.
pub(super) fn wws_of(f: &FontFace) -> Option<(&str, &str)> {
    f.wws.as_ref().map(|w| (w.0.as_str(), w.1.as_str()))
}

/// An installed face's WWS family and style (name IDs 21 and 22), if it has a WWS family that
/// differs from its typographic one; the WWS style is its style when the font gives none other.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn catalog_wws(c: &FaceInfo) -> Option<(&str, &str)> {
    c.wws_family.as_deref().map(|family| (family, c.wws_style.as_deref().unwrap_or(&c.style)))
}

/// The other family names an installed face is known by: its legacy family name (name ID 1) and
/// its family names in other languages.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn catalog_aliases(c: &FaceInfo) -> impl Iterator<Item = &str> {
    c.legacy_family.as_deref().into_iter().chain(c.localized_families.iter().map(|n| n.name.as_str()))
}

/// Is `family` the WWS family name of `f`?
pub(super) fn has_wws_family(f: &FontFace, family: &str) -> bool {
    f.wws.as_ref().is_some_and(|w| w.0.eq_ignore_ascii_case(family))
}

/// Is `family` the WWS family name of the installed face `c`?
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn has_catalog_wws_family(c: &FaceInfo, family: &str) -> bool {
    c.wws_family.as_deref().is_some_and(|w| w.eq_ignore_ascii_case(family))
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
    split_format_suffix(family).map(|(base, _)| base)
}

/// `family` split into the family and its font-format suffix (`Minion Pro (OTF)` → `Minion Pro`,
/// `OTF`), if it has one.
fn split_format_suffix(family: &str) -> Option<(&str, &str)> {
    const FORMATS: [&str; 5] = ["OTF", "TT", "TTF", "TTC", "T1"];
    let (base, suffix) = family.trim_end().strip_suffix(')')?.rsplit_once('(')?;
    let (base, suffix) = (base.trim_end(), suffix.trim());
    (!base.is_empty() && FORMATS.iter().any(|f| f.eq_ignore_ascii_case(suffix))).then_some((base, suffix))
}

/// The outline technology the format suffix of `family` names (`Minion Pro (OTF)`: CFF), after an
/// `$ID/` prefix; `None` without a suffix, or for `(T1)`, which names no technology DesignCraft
/// reads.
pub(super) fn suffix_technology(family: &str) -> Option<Technology> {
    let family = family.trim();
    let family = family.strip_prefix("$ID/").map_or(family, str::trim);
    let (_, suffix) = split_format_suffix(family)?;
    if suffix.eq_ignore_ascii_case("OTF") {
        Some(Technology::Cff)
    } else if suffix.eq_ignore_ascii_case("T1") {
        None
    } else {
        Some(Technology::TrueType)
    }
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
