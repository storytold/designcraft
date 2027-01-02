//! The paper a job prints on and how its pages go on it: `paper`, `orientation`, `position`, `scale`, `tile`,
//! `tileZeroPoint` and `thumbnails`.
//!
//! A job with none of them is the PDF of its pages, which the printer fits as `scaling` says. With one, the engine makes
//! the sheets itself ([`designcraft_pdf::sheets`]), so the PDF sent has the size of the paper.

use std::ops::RangeInclusive;

use designcraft_pdf::Standard;
use designcraft_pdf::sheets::{CustomPaper, MAX_SHEET_SIDE, Orient, PAPER_SIZES, PaperSize, Position, ScaleMode, SheetSetup, THUMBNAIL_COUNTS, Tile};
use serde_json::{Map, Value, json};

use super::color::ColorMode;
use super::selection::SIZES_DIFFER;
use super::separation::asks_for_proof;
use crate::Result;
use crate::cmd::bad;

mod job;
mod stock;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests;

pub(super) use job::{Laid, SHEETS_AS_PAGES, Sheets};
pub use job::{MARGINS_UNKNOWN, tile_zero_point};
pub(super) use stock::Ask;

/// The sides a paper may have, in points.
pub const PAPER_SIDES: RangeInclusive<f64> = 7.2..=MAX_SHEET_SIDE;
/// The range of `scale`'s percentages.
pub const SCALE_PERCENT: RangeInclusive<f64> = 1.0..=1000.0;
/// The numbers of thumbnails a sheet may hold.
pub const PER_SHEET: [u8; 8] = THUMBNAIL_COUNTS;

/// `paper.size` for a size of the user's own.
const CUSTOM: &str = "custom";
/// `paper.size` for the printer's own paper.
const DEFAULT: &str = "default";

/// `paper`: what the job prints on.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum PaperKey {
    /// The paper `media` names, or the printer's own.
    Printer,
    Named(&'static PaperSize),
    Custom(CustomPaper),
}

/// The keys of `file.print` that put its pages on sheets.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SheetKeys {
    paper: PaperKey,
    orientation: Orient,
    /// `None`: not given.
    position: Option<Position>,
    scale: ScaleMode,
    /// `scale` is given; without it the scale is `scaling`'s.
    scaled: bool,
    tile: Tile,
    /// `tileZeroPoint`; `None`: where the document's rulers have it.
    zero: Option<[f64; 2]>,
    thumbnails: Option<u8>,
    /// Marks, bleed or slug are asked for and thumbnails leave them out.
    marks_dropped: bool,
    /// `duplex` asks for both sides of the paper.
    two_sided: bool,
}

/// The id of a named paper: its name in lower case, with a hyphen for everything between its letters and digits.
fn paper_id(name: &str) -> String {
    let words: Vec<&str> = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).collect();
    words.join("-").to_ascii_lowercase()
}

/// `file.paperSizes`: the named papers.
pub(super) fn paper_sizes() -> Value {
    let sizes = PAPER_SIZES.iter().map(|size| json!({"id": paper_id(size.name), "name": size.name, "width": size.width, "height": size.height}));
    json!({"sizes": sizes.collect::<Vec<_>>()})
}

/// The id `paper.size` takes and the name of each named paper.
pub fn paper_names() -> Vec<(String, &'static str)> {
    PAPER_SIZES.iter().map(|size| (paper_id(size.name), size.name)).collect()
}

/// The name, width and height (points, upright) of the paper `paper.size` calls `id`.
pub fn paper_size(id: &str) -> Option<(&'static str, f64, f64)> {
    PAPER_SIZES.iter().find(|size| paper_id(size.name) == id).map(|size| (size.name, size.width, size.height))
}

/// The members of the object `key` of `p`, all of them among `known`; `None` without it.
fn members<'a>(id: &str, p: &'a Value, key: &str, known: &[&str]) -> Result<Option<&'a Map<String, Value>>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(members)) => match members.keys().find(|name| !known.contains(&name.as_str())) {
            Some(name) => Err(bad(id, format!("unknown `{key}.{name}` (one of {})", known.join(", ")))),
            None => Ok(Some(members)),
        },
        Some(v) => Err(bad(id, format!("`{key}` is an object of {}, not {v}", known.join(", ")))),
    }
}

/// The value `name` of `members`, not null.
fn member<'a>(members: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    members.get(name).filter(|v| !v.is_null())
}

/// The number `name` of the object `key` in `range`, `unit` after the range's end when it is refused.
fn number(id: &str, members: &Map<String, Value>, (key, name): (&str, &str), range: RangeInclusive<f64>, unit: &str) -> Result<Option<f64>> {
    let Some(v) = member(members, name) else { return Ok(None) };
    let number = v.as_f64().filter(|n| range.contains(n));
    number.map(Some).ok_or_else(|| bad(id, format!("`{key}.{name}` must be between {} and {} {unit}", range.start(), range.end())))
}

impl PaperKey {
    fn parse(id: &str, p: &Value) -> Result<Self> {
        const SIDES: [&str; 5] = ["width", "height", "offset", "gap", "transverse"];
        let Some(paper) = members(id, p, "paper", &["size", "width", "height", "offset", "gap", "transverse"])? else { return Ok(Self::Printer) };
        let ids = || PAPER_SIZES.iter().map(|size| paper_id(size.name)).chain([CUSTOM.to_owned(), DEFAULT.to_owned()]).collect::<Vec<_>>().join(", ");
        let size = match member(paper, "size") {
            None => DEFAULT,
            Some(Value::String(size)) => size.as_str(),
            Some(v) => return Err(bad(id, format!("`paper.size` must be a paper's id, not {v} ({})", ids()))),
        };
        if size == CUSTOM {
            return Self::custom(id, paper).map(Self::Custom);
        }
        if let Some(side) = SIDES.into_iter().find(|side| member(paper, side).is_some()) {
            return Err(bad(id, format!("`paper.{side}` applies to a custom size only")));
        }
        if size == DEFAULT {
            return Ok(Self::Printer);
        }
        let named = PAPER_SIZES.iter().find(|named| paper_id(named.name) == size);
        named.map(Self::Named).ok_or_else(|| bad(id, format!("`paper.size`: unknown paper `{size}` ({})", ids())))
    }

    fn custom(id: &str, paper: &Map<String, Value>) -> Result<CustomPaper> {
        let side = |name: &str| match member(paper, name) {
            Some(Value::String(auto)) if auto == "auto" => Ok(None),
            _ => number(id, paper, ("paper", name), PAPER_SIDES, "pt"),
        };
        let (width, height) = (side("width")?, side("height")?);
        let offset = number(id, paper, ("paper", "offset"), 0.0..=width.unwrap_or(MAX_SHEET_SIDE), "pt")?.unwrap_or(0.0);
        let gap = number(id, paper, ("paper", "gap"), 0.0..=MAX_SHEET_SIDE, "pt")?.unwrap_or(0.0);
        let transverse = match member(paper, "transverse") {
            None => false,
            Some(Value::Bool(on)) => *on,
            Some(_) => return Err(bad(id, "`paper.transverse` must be a boolean")),
        };
        Ok(CustomPaper { width, height, offset, gap, transverse })
    }
}

/// The one of `choices` that `key` names, `None` without it.
fn choice<T: Copy>(id: &str, v: Option<&Value>, key: &str, choices: &[(&str, T)]) -> Result<Option<T>> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(None) };
    let found = choices.iter().find(|(name, _)| v.as_str() == Some(*name)).map(|(_, choice)| *choice);
    let names = || choices.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ");
    found.map(Some).ok_or_else(|| bad(id, format!("`{key}` is one of {}, not {v}", names())))
}

const ORIENTATIONS: [(&str, Orient); 5] = [
    ("auto", Orient::Auto),
    ("portrait", Orient::Portrait),
    ("landscape", Orient::Landscape),
    ("reversePortrait", Orient::ReversePortrait),
    ("reverseLandscape", Orient::ReverseLandscape),
];

const POSITIONS: [(&str, Position); 4] = [
    ("center", Position::Center),
    ("topLeft", Position::TopLeft),
    ("centerHorizontally", Position::CenterHorizontally),
    ("centerVertically", Position::CenterVertically),
];

/// `scale` and `scaling`, and whether `scale` is given.
fn scale(id: &str, p: &Value) -> Result<(ScaleMode, bool)> {
    let exact = p.get("scaling").and_then(Value::as_str) == Some("exact");
    let Some(scale) = members(id, p, "scale", &["width", "height"])? else {
        return Ok((if exact { ScaleMode::Percent { width: 100.0, height: 100.0 } } else { ScaleMode::Fit }, false));
    };
    let side = |name: &str| -> Result<f64> { Ok(number(id, scale, ("scale", name), SCALE_PERCENT, "percent")?.unwrap_or(100.0)) };
    let mode = ScaleMode::Percent { width: side("width")?, height: side("height")? };
    if p.get("scaling").and_then(Value::as_str) == Some("shrinkToFit") {
        return Err(bad(id, "`scale` and `scaling` \"shrinkToFit\" exclude each other"));
    }
    Ok((mode, true))
}

fn tile(id: &str, p: &Value) -> Result<Tile> {
    let Some(tile) = members(id, p, "tile", &["mode", "overlap"])? else { return Ok(Tile::Off) };
    let overlap = number(id, tile, ("tile", "overlap"), 0.0..=MAX_SHEET_SIDE, "pt")?.unwrap_or(0.0);
    let modes = [("off", Tile::Off), ("auto", Tile::Auto { overlap }), ("autoJustified", Tile::Justified { overlap }), ("manual", Tile::Manual)];
    Ok(choice(id, member(tile, "mode"), "tile.mode", &modes)?.unwrap_or(Tile::Off))
}

fn thumbnails(id: &str, p: &Value) -> Result<Option<u8>> {
    if let Some(v) = p.get("thumbnails").filter(|v| !v.is_null() && !v.is_object()) {
        return Err(bad(id, format!("`thumbnails` prints several small pages on each sheet: {{\"perSheet\": how many}}, not {v}")));
    }
    let Some(thumbnails) = members(id, p, "thumbnails", &["perSheet"])? else { return Ok(None) };
    let count = member(thumbnails, "perSheet").and_then(Value::as_f64);
    let known = PER_SHEET.into_iter().find(|n| count == Some(f64::from(*n)));
    known.map(Some).ok_or_else(|| bad(id, format!("`thumbnails.perSheet` must be one of {}", PER_SHEET.map(|n| n.to_string()).join(", "))))
}

fn zero_point(id: &str, p: &Value) -> Result<Option<[f64; 2]>> {
    let Some(v) = p.get("tileZeroPoint").filter(|v| !v.is_null()) else { return Ok(None) };
    let list = v.as_array().map(Vec::as_slice).unwrap_or_default();
    // Farther than this from the page there is no page on any paper.
    let numbers: Vec<f64> = list.iter().filter_map(Value::as_f64).filter(|n| n.abs() <= 2.0 * MAX_SHEET_SIDE).collect();
    match numbers.as_slice() {
        [x, y] if list.len() == 2 => Ok(Some([*x, *y])),
        _ => Err(bad(id, format!("`tileZeroPoint` must be [x, y] in points from the page's corner, not {v}"))),
    }
}

/// Whether `p` asks for marks, bleed or slug, whose sides may be amounts of their own.
fn asks_for_marks(p: &Value) -> bool {
    let marks = match p.get("marks") {
        Some(Value::Object(marks)) => marks.values().any(|mark| *mark == Value::Bool(true)),
        marks => marks == Some(&Value::Bool(true)),
    };
    let area = |key: &str| !matches!(p.get(key), None | Some(Value::Null | Value::Bool(false)));
    marks || area("bleed") || area("slug")
}

impl SheetKeys {
    /// The keys in `p` as command `id` reads them, refused where one rules out another.
    pub(crate) fn parse(id: &str, p: &Value) -> Result<Self> {
        let paper = PaperKey::parse(id, p)?;
        let orientation = choice(id, p.get("orientation"), "orientation", &ORIENTATIONS)?.unwrap_or_default();
        let position = choice(id, p.get("position"), "position", &POSITIONS)?;
        let (scale, scaled) = scale(id, p)?;
        let (tile, zero, thumbnails) = (tile(id, p)?, zero_point(id, p)?, thumbnails(id, p)?);
        if thumbnails.is_some() {
            if scaled || tile != Tile::Off {
                return Err(bad(id, "`thumbnails` can't be combined with `scale` or `tile`"));
            }
            if ColorMode::resolve(id, p)? == ColorMode::Separations && !asks_for_proof(id, p)? {
                return Err(bad(id, "`thumbnails` can't be combined with separations: each plate needs a sheet of its own"));
            }
        }
        if tile != Tile::Off && scale == ScaleMode::Fit {
            return Err(bad(id, "`tile` needs `scaling` \"exact\" or `scale`"));
        }
        let marks_dropped = thumbnails.is_some() && asks_for_marks(p);
        let two_sided = matches!(p.get("duplex").and_then(Value::as_str), Some("longEdge" | "shortEdge"));
        Ok(Self { paper, orientation, position, scale, scaled, tile, zero, thumbnails, marks_dropped, two_sided })
    }

    /// Whether pages are shrunk to what they go on, a sheet or a thumbnail's place.
    fn fitted(&self) -> bool {
        self.scale == ScaleMode::Fit || self.thumbnails.is_some()
    }

    /// Whether a page larger than its sheet goes on as many as it takes.
    pub(super) fn tiled(&self) -> bool {
        matches!(self.tile, Tile::Auto { .. } | Tile::Justified { .. })
    }

    /// Whether the tiles of two pages can be on the two sides of one sheet of paper.
    pub(super) fn tiles_share_paper(&self) -> bool {
        self.tiled() && self.two_sided
    }

    /// How many pages one sheet of paper takes, on both sides when both print, where no page takes several.
    pub(super) fn pages_per_paper(&self) -> usize {
        usize::from(self.thumbnails.unwrap_or(1)) * if self.two_sided { 2 } else { 1 }
    }

    /// Whether the job's pages go on sheets the engine makes. Without them the job is the PDF of its pages.
    pub(super) fn active(&self) -> bool {
        self.paper != PaperKey::Printer
            || self.orientation != Orient::Auto
            || self.scaled
            || self.tile != Tile::Off
            || self.thumbnails.is_some()
            || (self.position.is_some() && self.scale != ScaleMode::Fit)
    }

    /// `p` as the job's pages are exported with it: thumbnails have no marks, bleed and slug.
    pub(super) fn page_params(&self, p: &Value) -> Value {
        let mut p = p.clone();
        if self.thumbnails.is_some()
            && let Some(p) = p.as_object_mut()
        {
            for key in ["marks", "bleed", "slug"] {
                p.insert(key.into(), json!(false));
            }
        }
        p
    }

    /// What of the keys has no effect beside the others.
    pub(super) fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.marks_dropped {
            out.push("printer's marks, bleed and slug aren't printed with thumbnails".to_owned());
        }
        if self.position.is_some()
            && let Some(why) = self.places_itself()
        {
            out.push(format!("`position` has no effect with {why}"));
        }
        out
    }

    /// What a job with `standard` says whose pages go onto sheets the engine makes.
    pub(super) fn standard_lost(&self, standard: Standard) -> Option<&'static str> {
        (self.active() && standard != Standard::None).then_some("Paper, scale and tiling: the printed pages don't keep the PDF standard")
    }

    /// What to say of a job whose pages have several sizes.
    pub(super) fn sizes_differ(&self) -> &'static str {
        if self.active() { "The pages differ in size; the scale is applied to each" } else { SIZES_DIFFER }
    }

    /// What decides where the pages stand instead of `position`.
    fn places_itself(&self) -> Option<&'static str> {
        if self.thumbnails.is_some() {
            Some("thumbnails")
        } else if self.tile != Tile::Off {
            Some("tiling")
        } else {
            (self.scale == ScaleMode::Fit).then_some("scale to fit")
        }
    }

    /// The setup without its paper, which [`stock`] finds.
    fn setup(&self, right_to_left: bool) -> SheetSetup {
        SheetSetup {
            orientation: self.orientation,
            position: self.position.unwrap_or_default(),
            scale: self.scale,
            tile: self.tile,
            thumbnails: self.thumbnails,
            right_to_left,
            ..SheetSetup::default()
        }
    }

    /// The position in effect, by its id.
    pub(super) fn position_id(&self) -> &'static str {
        let position = if self.places_itself().is_some() { Position::Center } else { self.position.unwrap_or_default() };
        POSITIONS.iter().find(|(_, choice)| *choice == position).map_or("center", |(id, _)| *id)
    }
}

/// How the keys read in the Print dialog and its Summary.
impl SheetKeys {
    pub(super) fn paper_label(&self, measure: impl Fn(f64) -> String) -> Option<String> {
        match &self.paper {
            PaperKey::Printer => None,
            PaperKey::Named(size) => Some(format!("{} ({} × {})", size.name, measure(size.width), measure(size.height))),
            PaperKey::Custom(custom) => {
                let side = |side: Option<f64>| side.map_or_else(|| "Auto".to_owned(), &measure);
                let mut label = format!("Custom ({} × {})", side(custom.width), side(custom.height));
                for (name, points) in [("Offset", custom.offset), ("Gap", custom.gap)] {
                    if points > 0.0 {
                        label.push_str(&format!(", {name} {}", measure(points)));
                    }
                }
                if custom.transverse {
                    label.push_str(", Transverse");
                }
                Some(label)
            }
        }
    }

    pub(super) fn orientation_label(&self) -> &'static str {
        match self.orientation {
            Orient::Auto => "Auto",
            Orient::Portrait => "Portrait",
            Orient::Landscape => "Landscape",
            Orient::ReversePortrait => "Reverse Portrait",
            Orient::ReverseLandscape => "Reverse Landscape",
        }
    }

    pub(super) fn scale_label(&self) -> String {
        match self.scale {
            _ if self.thumbnails.is_some() => "Scale To Fit".to_owned(),
            ScaleMode::Fit => "Scale To Fit".to_owned(),
            ScaleMode::Percent { width, height } if width == height => format!("{width}%"),
            ScaleMode::Percent { width, height } => format!("Width {width}%, Height {height}%"),
        }
    }

    /// The position, where it has an effect.
    pub(super) fn position_label(&self) -> Option<&'static str> {
        self.places_itself().is_none().then(|| match self.position.unwrap_or_default() {
            Position::Center => "Centered",
            Position::TopLeft => "Upper Left",
            Position::CenterHorizontally => "Centered Horizontally",
            Position::CenterVertically => "Centered Vertically",
        })
    }

    pub(super) fn tile_label(&self, measure: impl Fn(f64) -> String) -> Option<String> {
        match self.tile {
            Tile::Off => None,
            Tile::Auto { overlap } => Some(format!("Auto, overlap {}", measure(overlap))),
            Tile::Justified { overlap } => Some(format!("Auto Justified, overlap {}", measure(overlap))),
            Tile::Manual => Some("Manual".to_owned()),
        }
    }

    pub(super) fn thumbnails_label(&self) -> Option<String> {
        self.thumbnails.map(|count| format!("{count} per sheet"))
    }
}

/// Refuses what `file.print` would of the paper, orientation, scale, position, tile and thumbnails in `p`, for the Print
/// dialog. What depends on the pages or the printer is not looked at.
pub fn check_print_paper(p: &Value) -> Result<()> {
    SheetKeys::parse("file.print", p).map(|_| ())
}

/// Whether the job's own keys `given` over the stored settings `base` make plates, each of which needs a sheet of its own.
fn makes_plates(base: &Map<String, Value>, given: &Map<String, Value>) -> bool {
    let merged = ["colorMode", "grayscale", "separationsOutput"].into_iter().filter_map(|key| {
        let value = given.get(key).or_else(|| base.get(key))?;
        Some((key.to_owned(), value.clone()))
    });
    let merged = Value::Object(merged.collect());
    let separates = ColorMode::resolve("file.print", &merged).is_ok_and(|mode| mode == ColorMode::Separations);
    separates && asks_for_proof("file.print", &merged).is_ok_and(|proof| !proof)
}

/// Makes stored settings `base`, whose colour mode is settled, ready for the job's own keys `given` to merge over them: a
/// stored setting that a given one rules out gives way to it, and only then. Keys of `given` that rule each other out stay,
/// for the command to refuse.
pub(crate) fn settle_stored(base: &mut Map<String, Value>, given: &Map<String, Value>) {
    let plates = makes_plates(base, given);
    let given = |key: &str| given.get(key).filter(|v| !v.is_null());
    if given("scale").is_some() {
        base.remove("scaling");
    }
    if let Some(scaling) = given("scaling") {
        base.remove("scale");
        if scaling == "shrinkToFit" {
            base.remove("tile");
        }
    }
    if given("tile").and_then(|tile| tile.get("mode")).is_some_and(|mode| mode != "off") || given("scale").is_some() {
        base.remove("thumbnails");
    }
    if given("thumbnails").is_some() {
        base.remove("scale");
        base.remove("tile");
    }
    if plates {
        base.remove("thumbnails");
    }
    // Another size has none of the stored size's sides.
    if given("media").is_some() || given("paper").and_then(|paper| paper.get("size")).is_some() {
        base.remove("paper");
    }
}
