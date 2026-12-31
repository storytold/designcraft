//! The document's inks as a [`craft_prepress::InkSet`]: the four process inks, each spot swatch
//! with its color as the alternate, and the Ink Manager settings (aliases, spots to process).
//!
//! The document saves the Ink Manager by swatch name ([`designcraft_doc::InkManager`]); the set
//! is built from it whenever output needs it, so renaming or editing a swatch never leaves a
//! stale copy.
//!
//! [`ink_list`] resolves every ink the Ink Manager shows: its kind, print flag, neutral
//! density with its default, the plate it prints on, and spot inks that would print as
//! duplicate plates (#2949).

use std::collections::HashSet;

use craft_prepress::{Alternate, CmsConversion, Ink, InkId, InkSet, Process, Spot, neutral_density_from_l, normalize_name};
use designcraft_color::Color;
use designcraft_color::swatch::{ColorType, Swatch, SwatchValue};
use designcraft_doc::{Document, is_process_ink};

fn is_spot(w: &Swatch) -> bool {
    matches!(w.value, SwatchValue::Color { color_type: ColorType::Spot, .. })
}

/// The inks of `doc` with its Ink Manager settings applied. An alias whose target isn't a spot
/// swatch, or that would make a loop, is left out: that spot prints on its own plate.
pub fn ink_set(doc: &Document) -> InkSet {
    let mut set = InkSet::new();
    for w in doc.swatches.iter().filter(|w| is_spot(w)) {
        let SwatchValue::Color { color, .. } = w.value else { continue };
        let alternate = match color {
            designcraft_color::Color::Cmyk { c, m, y, k } => Alternate::Cmyk([c, m, y, k]),
            other => {
                let lab = other.to_lab();
                Alternate::Lab([lab.l, lab.a, lab.b])
            }
        };
        set.add(Ink::Spot(Spot { name: w.name.clone(), alternate, solidity: None }));
    }
    let spot_id = |set: &InkSet, name: &str| doc.swatch(name).filter(|w| is_spot(w)).and_then(|_| set.lookup(name));
    for name in &doc.inks.to_process {
        if let Some(id) = spot_id(&set, name) {
            set.set_to_process(id, true);
        }
    }
    for (from, to) in &doc.inks.aliases {
        if let (Some(from), Some(to)) = (spot_id(&set, from), spot_id(&set, to)) {
            set.alias(from, to);
        }
    }
    set.set_all_to_process(doc.inks.all_to_process);
    set
}

/// How spot swatch `name` prints: the spot swatch whose plate (or, converted, whose color) it
/// takes after aliases, and whether it prints as process color. A name the set doesn't hold
/// prints as itself on its own plate.
pub fn spot_output<'a>(doc: &'a Document, set: &InkSet, name: &'a str) -> (&'a str, bool) {
    let Some(id) = set.lookup(name) else { return (name, false) };
    let end = std::iter::successors(Some(id), |i| set.alias_of(*i)).take(set.len()).last().unwrap_or(id);
    let target = if end == id { name } else { swatch_of(doc, set, end).unwrap_or(name) };
    (target, set.plate_of(id).is_none())
}

/// The first spot swatch that is ink `id`.
fn swatch_of<'a>(doc: &'a Document, set: &InkSet, id: InkId) -> Option<&'a str> {
    doc.swatches.iter().filter(|w| is_spot(w)).find(|w| set.lookup(&w.name) == Some(id)).map(|w| w.name.as_str())
}

/// What an ink of [`ink_list`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InkKind {
    Process(Process),
    /// A spot colour swatch.
    Spot,
    /// A name with ink settings that is neither a process ink nor a spot swatch, such as a
    /// placed graphic's spot ink.
    Other,
}

/// Why two spot inks count as one ink printed on two plates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DuplicateReason {
    /// The names differ only in case or surrounding whitespace.
    SameName,
    /// The colours are equal in the same colour model.
    SameColor,
}

/// Another spot ink that prints the same ink on a plate of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Duplicate {
    pub name: String,
    pub reason: DuplicateReason,
}

/// One ink as the Ink Manager lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct DocInk {
    pub name: String,
    pub kind: InkKind,
    /// The Ink Manager's print setting ([`designcraft_doc::InkManager::prints`]): whether separated
    /// output makes a plate for this ink. Composite PDF and Separations Preview still show it.
    pub print: bool,
    /// The typed neutral density, else the default; `None` only for an [`InkKind::Other`]
    /// ink without a typed value.
    pub neutral_density: Option<f32>,
    pub default_neutral_density: Option<f32>,
    /// The ink whose plate it prints on: itself or the end of its alias chain. `None` when it
    /// prints as process colour.
    pub plate: Option<String>,
    /// Its own Ink Alias setting.
    pub alias: Option<String>,
    /// Its own Convert to Process setting (All Spots to Process is the document's).
    pub to_process: bool,
    /// Spot inks printing the same ink on plates of their own, the first
    /// [`MAX_DUPLICATES_LISTED`] in Swatches panel order. Empty for an ink that doesn't print.
    pub duplicates: Vec<Duplicate>,
    /// How many more such inks there are beyond `duplicates`.
    pub more_duplicates: usize,
}

/// Every ink of `doc`: the four process inks, the spot swatches in Swatches panel order, then
/// the names with ink settings that are neither ([`InkKind::Other`]) in the order they were
/// set. A spot swatch named exactly as a process ink is that process ink and has no row.
pub fn ink_list(doc: &Document) -> Vec<DocInk> {
    let set = ink_set(doc);
    let typed = |name: &str| doc.inks.settings(name).and_then(|s| s.neutral_density);
    let mut out: Vec<DocInk> = Process::ALL
        .into_iter()
        .map(|p| {
            let default = Some(p.neutral_density());
            DocInk {
                name: p.name().to_string(),
                kind: InkKind::Process(p),
                print: doc.inks.prints(p.name()),
                neutral_density: typed(p.name()).or(default),
                default_neutral_density: default,
                plate: Some(p.name().to_string()),
                alias: None,
                to_process: false,
                duplicates: Vec::new(),
                more_duplicates: 0,
            }
        })
        .collect();

    let mut cms: Option<CmsConversion> = None;
    let mut seen = HashSet::new();
    // Each spot row's colour, for duplicate detection.
    let mut colors: Vec<(usize, Color)> = Vec::new();
    for w in doc.swatches.iter().filter(|w| is_spot(w)) {
        let SwatchValue::Color { color, .. } = w.value else { continue };
        let Some(id) = set.lookup(&w.name) else { continue };
        if matches!(set.get(id), Some(Ink::Process(_))) || !seen.insert(id.index()) {
            continue;
        }
        let default = spot_density(&set, id, color, cms.get_or_insert_with(printing_cms));
        let (target, converted) = spot_output(doc, &set, &w.name);
        colors.push((out.len(), color));
        out.push(DocInk {
            name: w.name.clone(),
            kind: InkKind::Spot,
            print: doc.inks.prints(&w.name),
            neutral_density: typed(&w.name).or(Some(default)),
            default_neutral_density: Some(default),
            plate: (!converted).then(|| target.to_string()),
            alias: doc.inks.aliases.iter().find(|(a, _)| *a == w.name).map(|(_, t)| t.clone()),
            to_process: doc.inks.to_process.contains(&w.name),
            duplicates: Vec::new(),
            more_duplicates: 0,
        });
    }
    mark_duplicates(&mut out, &colors);

    for s in &doc.inks.inks {
        if is_process_ink(&s.name) || out.iter().any(|i| i.name == s.name) {
            continue;
        }
        // All Spots to Process converts a placed graphic's spot inks too.
        let converted = doc.inks.all_to_process;
        out.push(DocInk {
            name: s.name.clone(),
            kind: InkKind::Other,
            print: s.print,
            neutral_density: s.neutral_density,
            default_neutral_density: None,
            plate: (!converted).then(|| s.name.clone()),
            alias: None,
            to_process: false,
            duplicates: Vec::new(),
            more_duplicates: 0,
        });
    }
    out
}

/// Whether output makes a plate for ink `name`, a plate name as [`craft_prepress::Plates`]
/// lists it: process names as [`designcraft_doc::InkManager::prints`] matches them, spot names
/// compared after [`normalize_name`].
pub fn prints(doc: &Document, name: &str) -> bool {
    let name = normalize_name(name);
    if is_process_ink(&name) {
        return doc.inks.prints(&name);
    }
    doc.inks.inks.iter().find(|s| !is_process_ink(&s.name) && normalize_name(&s.name) == name).is_none_or(|s| s.print)
}

/// The working CMYK space as output converts to it, built as the Separations Preview builds
/// its printing condition; FOGRA39 when the output intent can't be read.
fn printing_cms() -> CmsConversion {
    designcraft_color::cms::active()
        .output_intent()
        .ok()
        .and_then(|intent| CmsConversion::new(&intent.icc).ok())
        .unwrap_or_else(CmsConversion::fogra39)
}

/// A spot ink's default neutral density: from the L\* of the CMYK it prints as when converted
/// to process colour, or of its swatch colour when that conversion fails.
fn spot_density(set: &InkSet, id: InkId, color: Color, cms: &CmsConversion) -> f32 {
    let lab = match set.spot_cmyk(id, cms) {
        Some([c, m, y, k]) => Color::Cmyk { c, m, y, k }.to_lab(),
        None => color.to_lab(),
    };
    neutral_density_from_l(lab.l)
}

/// How many duplicates a row of [`ink_list`] names; [`DocInk::more_duplicates`] counts the rest, so a
/// palette of many same-colour spots doesn't list every pair.
pub const MAX_DUPLICATES_LISTED: usize = 8;

/// Fills `duplicates` among the spot rows `colors` names (row index and swatch colour) that
/// print, on their own plate: an ink output makes no plate for duplicates nothing.
fn mark_duplicates(out: &mut [DocInk], colors: &[(usize, Color)]) {
    let key = |name: &str| name.trim().to_lowercase();
    // Row, colour, name compared case- and space-blind, and the name itself.
    let own: Vec<(usize, Color, String, String)> = colors
        .iter()
        .filter_map(|&(i, c)| {
            let ink = out.get(i).filter(|ink| ink.print && ink.plate.as_deref() == Some(ink.name.as_str()))?;
            Some((i, c, key(&ink.name), ink.name.clone()))
        })
        .collect();
    for (n, (a, ca, ka, na)) in own.iter().enumerate() {
        for (b, cb, kb, nb) in &own[n + 1..] {
            let reason = if ka == kb {
                DuplicateReason::SameName
            } else if same_color(*ca, *cb) {
                DuplicateReason::SameColor
            } else {
                continue;
            };
            note_duplicate(out, *a, nb, reason);
            note_duplicate(out, *b, na, reason);
        }
    }
}

/// Adds `name` to row `row`'s duplicates, or counts it once the row names
/// [`MAX_DUPLICATES_LISTED`].
fn note_duplicate(out: &mut [DocInk], row: usize, name: &str, reason: DuplicateReason) {
    let Some(ink) = out.get_mut(row) else { return };
    if ink.duplicates.len() < MAX_DUPLICATES_LISTED {
        ink.duplicates.push(Duplicate { name: name.to_string(), reason });
    } else {
        ink.more_duplicates += 1;
    }
}

/// Same colour model with every component equal to 0.1 percent.
fn same_color(a: Color, b: Color) -> bool {
    let q = |v: f32| (v * 1000.0).round() as i64;
    match (a, b) {
        (Color::Cmyk { c, m, y, k }, Color::Cmyk { c: c2, m: m2, y: y2, k: k2 }) => [c, m, y, k].map(q) == [c2, m2, y2, k2].map(q),
        (Color::Rgb { r, g, b }, Color::Rgb { r: r2, g: g2, b: b2 }) => [r, g, b].map(q) == [r2, g2, b2].map(q),
        (Color::Gray { k }, Color::Gray { k: k2 }) => q(k) == q(k2),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_color::Color;
    use designcraft_doc::build::NewDocument;

    fn spot(d: &mut Document, name: &str, color: Color) {
        d.swatches.push(Swatch {
            name: name.into(),
            value: SwatchValue::Color { color, color_type: ColorType::Spot },
            locked: false,
            named: true,
            hidden: false,
        });
    }

    #[test]
    fn aliases_follow_chains_and_converted_inks_print_as_process() {
        let mut d = Document::new(&NewDocument::default());
        spot(&mut d, "Gold", Color::Cmyk { c: 0.0, m: 0.2, y: 0.8, k: 0.1 });
        spot(&mut d, "Bronze", Color::Rgb { r: 0.6, g: 0.4, b: 0.2 });
        spot(&mut d, "Copper", Color::Cmyk { c: 0.0, m: 0.5, y: 0.6, k: 0.2 });
        d.inks.aliases = vec![("Gold".into(), "Bronze".into()), ("Bronze".into(), "Copper".into()), ("Copper".into(), "Gold".into())];
        d.inks.to_process = vec!["Copper".into()];
        let set = ink_set(&d);
        assert_eq!(set.spots().map(|(_, s)| s.name.as_str()).collect::<Vec<_>>(), ["Gold", "Bronze", "Copper"]);
        // The loop-closing alias is refused, so Gold → Bronze → Copper, which is converted.
        assert_eq!(spot_output(&d, &set, "Gold"), ("Copper", true));
        assert_eq!(spot_output(&d, &set, "Copper"), ("Copper", true));
        d.inks.to_process.clear();
        let set = ink_set(&d);
        assert_eq!(spot_output(&d, &set, "Bronze"), ("Copper", false));
        assert_eq!(spot_output(&d, &set, "Unknown"), ("Unknown", false));
        d.inks.all_to_process = true;
        assert!(spot_output(&d, &ink_set(&d), "Gold").1);
    }

    #[test]
    fn spots_differing_in_case_are_duplicates_until_aliased() {
        let mut d = Document::new(&NewDocument::default());
        spot(&mut d, "Metallic Gold", Color::Cmyk { c: 0.0, m: 0.2, y: 0.8, k: 0.1 });
        spot(&mut d, "METALLIC GOLD", Color::Cmyk { c: 0.0, m: 0.25, y: 0.7, k: 0.1 });
        spot(&mut d, "Navy", Color::Cmyk { c: 1.0, m: 0.8, y: 0.0, k: 0.4 });
        let dups = |d: &Document, name: &str| {
            let list = ink_list(d);
            let ink = list.iter().find(|i| i.name == name).cloned();
            ink.map(|i| (i.plate, i.duplicates)).unwrap_or_default()
        };
        let (plate, of_mixed) = dups(&d, "Metallic Gold");
        assert_eq!(plate.as_deref(), Some("Metallic Gold"), "each prints on its own plate");
        assert_eq!(of_mixed, [Duplicate { name: "METALLIC GOLD".into(), reason: DuplicateReason::SameName }]);
        let (plate, of_upper) = dups(&d, "METALLIC GOLD");
        assert_eq!(plate.as_deref(), Some("METALLIC GOLD"));
        assert_eq!(of_upper, [Duplicate { name: "Metallic Gold".into(), reason: DuplicateReason::SameName }]);
        assert!(dups(&d, "Navy").1.is_empty());
        d.inks.aliases.push(("METALLIC GOLD".into(), "Metallic Gold".into()));
        assert!(dups(&d, "Metallic Gold").1.is_empty() && dups(&d, "METALLIC GOLD").1.is_empty(), "the alias clears both");
    }

    #[test]
    fn a_spot_that_does_not_print_duplicates_nothing() {
        let mut d = Document::new(&NewDocument::default());
        let gold = Color::Cmyk { c: 0.0, m: 0.2, y: 0.8, k: 0.1 };
        spot(&mut d, "Gold", gold);
        spot(&mut d, "Gold 2", gold);
        let dups = |d: &Document, name: &str| ink_list(d).into_iter().find(|i| i.name == name).map(|i| i.duplicates).unwrap_or_default();
        assert!(!dups(&d, "Gold").is_empty(), "the same colour on two plates");
        d.inks.set("Gold 2", |s| s.print = false);
        assert!(dups(&d, "Gold").is_empty() && dups(&d, "Gold 2").is_empty(), "output makes one plate");
    }

    #[test]
    fn darker_spots_default_to_higher_densities_within_range() {
        let mut d = Document::new(&NewDocument::default());
        spot(&mut d, "Gold", Color::Cmyk { c: 0.0, m: 0.1, y: 0.5, k: 0.0 });
        spot(&mut d, "Navy", Color::Rgb { r: 0.05, g: 0.08, b: 0.3 });
        let list = ink_list(&d);
        let density = |name: &str| list.iter().find(|i| i.name == name).and_then(|i| i.default_neutral_density);
        let (Some(gold), Some(navy)) = (density("Gold"), density("Navy")) else { panic!("spot defaults: {list:?}") };
        assert!(navy > gold, "Navy {navy} is darker than Gold {gold}");
        let range = craft_prepress::MIN_NEUTRAL_DENSITY..=craft_prepress::MAX_NEUTRAL_DENSITY;
        assert!(range.contains(&gold) && range.contains(&navy), "{gold} {navy}");
    }
}
