//! Separations, the proof of them and Simulate Overprint: which of a job's pages are made from
//! plates, which inks print and how each is screened, and Flip and Negative for film.
//!
//! The settings are read here on every platform; [`plates`] makes the pages.

use std::ops::RangeInclusive;

use craft_prepress::{MAX_BANDED_PIXELS, Process, normalize_name};
use designcraft_color::cms;
use designcraft_doc::Document;
use designcraft_pdf::inks::{self, InkKind};
use designcraft_pdf::{ColorConversion, PageSheet, Standard};
use serde_json::{Map, Value, json};

use super::bool_opt;
use super::color::ColorMode;
use super::graphics::number;
use crate::cmd::bad;
use crate::{Result, Session};

mod placed;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod plates;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests;

/// `plateResolution`'s range, in dpi.
pub const PLATE_RESOLUTIONS: RangeInclusive<f64> = 150.0..=2400.0;
/// `plateResolution` when it isn't given.
pub const DEFAULT_PLATE_RESOLUTION: f64 = 600.0;
/// The range of an ink's `frequency`, in lines per inch.
pub const SCREEN_FREQUENCIES: RangeInclusive<f64> = 10.0..=400.0;

/// The Screening menu's choices besides Default: a frequency for every ink and a `plateResolution`.
pub const SCREEN_PRESETS: [(f64, f64); 3] = [(60.0, 600.0), (85.0, 1200.0), (150.0, 2400.0)];

/// The most pixels across a page that craft-prepress separates in bands; it has no name for this limit.
const PLATE_WIDTH: f64 = 8192.0;

/// Said when no page has ink on a plate that prints.
pub(super) const NO_INK: &str = "no page has ink on a plate that prints";

/// Pixels a halftone cell needs a side for 17 grey levels.
#[cfg(not(target_arch = "wasm32"))]
const PIXELS_PER_CELL: f64 = 4.0;

/// Flip and Negative: how the pictures of grey pages and plates are turned for film.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Film {
    /// Left and right change places.
    pub(crate) horizontal: bool,
    /// Top and bottom change places.
    pub(crate) vertical: bool,
    pub(crate) negative: bool,
}

impl Film {
    fn parse(id: &str, p: &Value) -> Result<Self> {
        let (horizontal, vertical) = match p.get("flip") {
            None | Some(Value::Null) => (false, false),
            Some(v) => match v.as_str() {
                Some("none") => (false, false),
                Some("horizontal") => (true, false),
                Some("vertical") => (false, true),
                Some("both") => (true, true),
                _ => return Err(bad(id, format!("`flip` is one of none, horizontal, vertical, both, not {v}"))),
            },
        };
        Ok(Self { horizontal, vertical, negative: bool_opt(id, p, "negative", false)? })
    }

    fn turns(self) -> bool {
        self != Self::default()
    }

    /// The value of `flip`.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn flip_id(self) -> &'static str {
        match (self.horizontal, self.vertical) {
            (false, false) => "none",
            (true, false) => "horizontal",
            (false, true) => "vertical",
            (true, true) => "both",
        }
    }

    /// The flip as the Flip menu names it.
    pub(super) fn flip_label(self) -> &'static str {
        match (self.horizontal, self.vertical) {
            (false, false) => "None",
            (true, false) => "Horizontal",
            (false, true) => "Vertical",
            (true, true) => "Horizontal & Vertical",
        }
    }

    /// How the film reads and whether it is positive.
    pub(super) fn reading(self) -> &'static str {
        match (self.horizontal, self.vertical, self.negative) {
            (false, false, false) => "right reading with the emulsion facing you, positive",
            (true, false, false) => "wrong reading (mirrored), positive",
            (false, true, false) => "upside down, positive",
            (true, true, false) => "right reading with the emulsion facing away, positive",
            (false, false, true) => "right reading with the emulsion facing you, negative",
            (true, false, true) => "wrong reading (mirrored), negative",
            (false, true, true) => "upside down, negative",
            (true, true, true) => "right reading with the emulsion facing away, negative",
        }
    }

    /// Turns a page of grey `pixels`, a byte each and `width` a row.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn apply(self, pixels: &mut [u8], width: usize) {
        if width == 0 {
            return;
        }
        // Both flips turn the page by 180 degrees, which reverses all its pixels.
        if self.vertical {
            pixels.reverse();
        }
        if self.horizontal != self.vertical {
            pixels.chunks_exact_mut(width).for_each(<[u8]>::reverse);
        }
        if self.negative {
            pixels.iter_mut().for_each(|v| *v = 255 - *v);
        }
    }
}

/// An entry of `inks`: what the job sets for one ink.
#[derive(Clone, Debug, PartialEq)]
struct InkChoice {
    ink: String,
    print: Option<bool>,
    frequency: Option<f64>,
    angle: Option<f64>,
}

impl InkChoice {
    fn parse(id: &str, entry: &Value) -> Result<Self> {
        const KEYS: [&str; 4] = ["ink", "print", "frequency", "angle"];
        let object = entry.as_object().ok_or_else(|| bad(id, format!("bad entry of `inks`: {entry} (an object with {})", KEYS.join(", "))))?;
        if let Some(key) = object.keys().find(|key| !KEYS.contains(&key.as_str())) {
            return Err(bad(id, format!("unknown `inks` setting `{key}` (one of {})", KEYS.join(", "))));
        }
        let ink = match object.get("ink") {
            Some(Value::String(name)) if (1..=127).contains(&name.len()) && name != "All" && name != "None" => name.clone(),
            Some(v) => return Err(bad(id, format!("`inks`: {v} isn't an ink name"))),
            None => return Err(bad(id, "each entry of `inks` needs `ink`")),
        };
        let print = match object.get("print") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(on)) => Some(*on),
            Some(_) => return Err(bad(id, "`inks`: `print` must be a boolean")),
        };
        let frequency = match object.get("frequency") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let lpi = v.as_f64().filter(|lpi| SCREEN_FREQUENCIES.contains(lpi));
                let (least, most) = (SCREEN_FREQUENCIES.start(), SCREEN_FREQUENCIES.end());
                let lpi = lpi.ok_or_else(|| bad(id, format!("`inks.frequency` of {ink} is a number from {least} to {most}, not {v}")))?;
                Some((lpi * 10.0).round() / 10.0)
            }
        };
        let angle = match object.get("angle") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_f64()
                    .filter(|a| a.is_finite())
                    .map(turn)
                    .ok_or_else(|| bad(id, format!("`inks.angle` of {ink} is a number of degrees, not {v}")))?,
            ),
        };
        Ok(Self { ink, print, frequency, angle })
    }
}

/// `degrees` from 0 up to 360, to three decimals.
fn turn(degrees: f64) -> f64 {
    ((degrees.rem_euclid(360.0) * 1000.0).round() / 1000.0) % 360.0
}

fn same_ink(a: &str, b: &str) -> bool {
    normalize_name(a) == normalize_name(b)
}

/// What the pages of a job are made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pages {
    /// The PDF's own pages.
    Composite,
    /// A page for each plate.
    Plates,
    /// A picture of each page as its plates print it.
    Proof,
    /// A picture of each page with every ink, where overprinting inks mix.
    Overprint,
}

/// The separation, overprint and film settings of a job.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Separation {
    pub(crate) mode: ColorMode,
    pub(crate) pages: Pages,
    pub(crate) film: Film,
    /// `plateResolution`, in dpi.
    pub(crate) dpi: f64,
    choices: Vec<InkChoice>,
}

impl Separation {
    /// The settings `p` asks for as command `id`. Settings without an effect in the job's colour
    /// mode are checked and ignored, except those that would print something else than asked for.
    pub(crate) fn parse(id: &str, p: &Value) -> Result<Self> {
        let mode = ColorMode::resolve(id, p)?;
        let choices = match p.get("inks") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(entries)) => entries.iter().map(|entry| InkChoice::parse(id, entry)).collect::<Result<Vec<_>>>()?,
            Some(v) => return Err(bad(id, format!("`inks` is a list of {{ink, print, frequency, angle}}, not {v}"))),
        };
        for (at, choice) in choices.iter().enumerate() {
            if choices.iter().take(at).any(|before| same_ink(&before.ink, &choice.ink)) {
                return Err(twice(id, &choice.ink));
            }
        }
        let film = Film::parse(id, p)?;
        let dpi = number(id, p, "plateResolution", PLATE_RESOLUTIONS)?.unwrap_or(DEFAULT_PLATE_RESOLUTION);
        let proof = asks_for_proof(id, p)?;
        let overprint = bool_opt(id, p, "simulateOverprint", false)?;
        let pages = match (mode, overprint) {
            (ColorMode::Separations, true) => {
                return Err(bad(id, "Simulate Overprint is for composite output; separations keep overprint on the plates"));
            }
            (ColorMode::Unchanged, true) => {
                return Err(bad(id, "`simulateOverprint` needs a composite colour mode other than Leave Unchanged"));
            }
            (_, true) => Pages::Overprint,
            (ColorMode::Separations, false) if proof => Pages::Proof,
            (ColorMode::Separations, false) => Pages::Plates,
            (_, false) => Pages::Composite,
        };
        if film.turns() {
            if !matches!(mode, ColorMode::Gray | ColorMode::Separations) {
                return Err(bad(id, "`flip` and `negative` apply to Composite Gray and separations"));
            }
            if pages == Pages::Proof {
                return Err(bad(id, "Flip and Negative apply to plates, not to a proof"));
            }
        }
        if pages == Pages::Overprint && bool_opt(id, p, "asBitmap", false)? {
            return Err(bad(id, "`asBitmap` can't be used with `simulateOverprint`: pages are already bitmaps"));
        }
        Ok(Self { mode, pages, film, dpi, choices })
    }

    /// The inks of the job on `doc`, whose Ink Manager settings are the job's, in the order their
    /// plates print: the document's, then those of its placed graphics. What the job sets for an ink
    /// that isn't one of them has no effect.
    pub(crate) fn inks(&self, id: &str, doc: &Document) -> Result<Vec<JobInk>> {
        let mut out: Vec<JobInk> = inks::ink_list(doc).into_iter().map(|ink| JobInk::new(doc, ink.name, ink.kind, ink.plate)).collect();
        let separates = matches!(self.pages, Pages::Plates | Pages::Proof);
        let placed = if separates { placed::spots(doc) } else { Vec::new() };
        for name in placed {
            // A placed page goes into the job's PDF as it is: no setting converts or moves its inks, also where the document
            // has a spot of that name whose own objects print elsewhere.
            match out.iter_mut().find(|ink| !matches!(ink.kind, InkKind::Process(_)) && same_ink(&ink.name, &name)) {
                Some(ink) => ink.plate = Some(ink.name.clone()),
                None => out.push(JobInk::new(doc, name.clone(), InkKind::Other, Some(name))),
            }
        }
        let mut set = vec![false; out.len()];
        for choice in &self.choices {
            let exact = out.iter().position(|ink| same_ink(&ink.name, &choice.ink));
            // A process ink in any case, unless a spot has that name.
            let at = exact.or_else(|| {
                let process = designcraft_doc::process_ink_name(&choice.ink)?;
                out.iter().position(|ink| ink.name == process)
            });
            let Some(at) = at else { continue };
            let (Some(ink), Some(set)) = (out.get_mut(at), set.get_mut(at)) else { continue };
            if std::mem::replace(set, true) {
                return Err(twice(id, &ink.name));
            }
            ink.take(choice);
        }
        if self.pages == Pages::Plates {
            out.iter().filter(|ink| ink.print && ink.own_plate()).try_for_each(|ink| ink.check_screen(self.dpi)).map_err(|why| bad(id, why))?;
        }
        Ok(out)
    }

    /// The room beside the page information for the names of the plates' inks; 0 for pages that aren't plates.
    pub(super) fn ink_name_room(&self, inks: &[JobInk]) -> f64 {
        let printed = inks.iter().filter(|ink| self.pages == Pages::Plates && ink.print && ink.own_plate());
        designcraft_pdf::ink_name_room(printed.map(|ink| ink.name.as_str()))
    }

    /// Refuses, as command `id`, a job of plates of `pages` that can't print whatever is on them: none of its `inks` prints, or
    /// the screen of a process ink is too fine for the resolution a large page is separated at. Every page has the process
    /// plates; which pages have a spot ink shows only once they are made.
    pub(super) fn check_pages(&self, id: &str, inks: &[JobInk], pages: &[PageSheet]) -> Result<()> {
        if !matches!(self.pages, Pages::Plates | Pages::Proof) {
            return Ok(());
        }
        if !inks.iter().any(|ink| ink.print && ink.own_plate()) {
            return Err(bad(id, NO_INK));
        }
        if self.pages == Pages::Proof {
            return Ok(());
        }
        let screened = || inks.iter().filter(|ink| ink.print && ink.own_plate() && matches!(ink.kind, InkKind::Process(_)));
        for page in pages {
            let dpi = page_resolution([page.media.width(), page.media.height()], self.dpi);
            screened().try_for_each(|ink| ink.check_screen(dpi)).map_err(|why| bad(id, format!("page {}: {why}. {SEPARATED_AT}", page.label)))?;
        }
        Ok(())
    }

    /// What a job says that prints several plates of a page on both sides of the paper.
    pub(super) fn plates_on_both_sides(&self, inks: &[JobInk], two_sided: bool) -> Option<&'static str> {
        let several = self.pages == Pages::Plates && inks.iter().filter(|ink| ink.print && ink.own_plate()).count() > 1;
        (two_sided && several)
            .then_some("Plates are printed on both sides of the paper: turn two-sided printing off to have each on a sheet of its own")
    }

    /// The ink `name` of a page that [`Self::inks`] doesn't list, with what the job sets for it.
    #[cfg(not(target_arch = "wasm32"))]
    fn unlisted(&self, doc: &Document, name: &str) -> JobInk {
        let mut ink = JobInk::new(doc, name.to_owned(), InkKind::Other, Some(name.to_owned()));
        if let Some(choice) = self.choices.iter().find(|choice| same_ink(&choice.ink, name)) {
            ink.take(choice);
        }
        ink
    }

    /// What a job of plates says when the settings of `doc` convert a spot ink, or put it on another ink's plate, that a placed
    /// PDF paints: that one keeps its own plate.
    pub(super) fn placed_spots_stay(&self, doc: &Document) -> Option<&'static str> {
        if !matches!(self.pages, Pages::Plates | Pages::Proof) {
            return None;
        }
        let inks = &doc.inks;
        let moved = |name: &String| {
            inks.all_to_process
                || inks.to_process.iter().any(|converted| same_ink(converted, name))
                || inks.aliases.iter().any(|(alias, _)| same_ink(alias, name))
        };
        placed::spots(doc)
            .iter()
            .any(moved)
            .then_some("Spot inks of placed PDFs aren't converted to process or moved to another ink: they keep their own plates")
    }

    /// For each page a job of `pages` pages prints, the page it is made of, when every plate that prints
    /// has ink on every page: the most there can be, as which plates are blank shows only once they are
    /// made. `None` when the job prints its pages one for one.
    pub(super) fn most_plates(&self, inks: &[JobInk], pages: usize) -> Option<Vec<usize>> {
        let plates = inks.iter().filter(|ink| ink.print && ink.own_plate()).count();
        (self.pages == Pages::Plates).then(|| (0..pages).flat_map(|page| std::iter::repeat_n(page, plates)).collect())
    }

    /// The job's screens on its `inks`, as the Screening menu names them.
    pub(super) fn screening(&self, inks: &[JobInk]) -> String {
        let plates = || inks.iter().filter(|ink| ink.own_plate());
        let every = |frequency: Option<f64>| plates().all(|ink| !ink.turned && ink.frequency == frequency);
        if every(None) {
            return "Default".into();
        }
        let preset = SCREEN_PRESETS.into_iter().find(|&(lpi, dpi)| dpi == self.dpi && every(Some(lpi)));
        preset.map_or_else(|| "Custom".into(), |(lpi, dpi)| format!("{lpi} lpi / {dpi} dpi"))
    }
}

/// What follows the refusal of a screen that is too fine for a page.
pub(super) const SEPARATED_AT: &str = "The page is separated at no more: choose a coarser screen";

/// The resolution in dpi that a page of `size` points is separated at when `dpi` is asked for: craft-prepress lowers it for a
/// large one.
fn page_resolution([width, height]: [f64; 2], dpi: f64) -> f64 {
    let (width, height) = (width.max(1.0), height.max(1.0));
    let by_area = (f64::from(MAX_BANDED_PIXELS) * 0.999 / (width * height)).sqrt();
    dpi.min(72.0 * by_area.min(PLATE_WIDTH / width))
}

/// Whether `p` asks for a proof of the plates where it asks for separations.
pub(super) fn asks_for_proof(id: &str, p: &Value) -> Result<bool> {
    match p.get("separationsOutput") {
        None | Some(Value::Null) => Ok(false),
        Some(v) => match v.as_str() {
            Some("plates") => Ok(false),
            Some("proof") => Ok(true),
            _ => Err(bad(id, format!("`separationsOutput` is one of plates, proof, not {v}"))),
        },
    }
}

fn twice(id: &str, ink: &str) -> crate::EngineError {
    bad(id, format!("`inks` names `{ink}` twice"))
}

/// Refuses the separation, overprint and film settings in `p` that `file.print` would refuse whatever
/// the document's inks are, for the Print dialog.
pub fn check_print_separations(p: &Value) -> Result<()> {
    Separation::parse("file.print", p).map(drop)
}

/// The screen the document sets for ink `name`: its frequency in lines per inch and its angle.
/// Documents hold neither, so the output device screens the plate, at the ink's default angle. Once they
/// do, this is `designcraft_pdf::inks::screen`, its `f32`s rounded as [`InkChoice`] rounds the job's.
fn document_screen(_doc: &Document, _name: &str) -> (Option<f64>, Option<f64>) {
    (None, None)
}

/// The screen angle of an ink nothing sets one for.
fn default_angle(kind: InkKind) -> f64 {
    match kind {
        InkKind::Process(Process::Cyan) => 105.0,
        InkKind::Process(Process::Magenta) => 75.0,
        InkKind::Process(Process::Yellow) => 90.0,
        InkKind::Process(Process::Black) | InkKind::Spot | InkKind::Other => 45.0,
    }
}

/// An ink of a job.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct JobInk {
    pub(crate) name: String,
    pub(crate) kind: InkKind,
    /// Whether its plate prints.
    pub(crate) print: bool,
    /// The ink whose plate it prints on; `None` when it prints as process colour.
    pub(crate) plate: Option<String>,
    /// Lines per inch of its halftone; `None` leaves screening to the device.
    pub(crate) frequency: Option<f64>,
    pub(crate) angle: f64,
    /// Whether the job sets `angle`.
    turned: bool,
}

impl JobInk {
    fn new(doc: &Document, name: String, kind: InkKind, plate: Option<String>) -> Self {
        let (frequency, angle) = document_screen(doc, &name);
        let print = inks::prints(doc, &name);
        Self { name, kind, print, plate, frequency, angle: angle.unwrap_or(default_angle(kind)), turned: false }
    }

    /// Whether it has a plate: a spot printed as process colour or on another ink's plate has none.
    pub(crate) fn own_plate(&self) -> bool {
        self.plate.as_deref().is_some_and(|plate| same_ink(plate, &self.name))
    }

    fn take(&mut self, choice: &InkChoice) {
        self.print = choice.print.unwrap_or(self.print);
        self.frequency = choice.frequency.or(self.frequency);
        self.angle = choice.angle.unwrap_or(self.angle);
        self.turned = choice.angle.is_some();
    }

    /// Why its halftone can't be made at `dpi`: its cells would be smaller than two pixels.
    fn check_screen(&self, dpi: f64) -> std::result::Result<(), String> {
        // With room for a resolution rounded to `f32`.
        match self.frequency {
            Some(lpi) if lpi > dpi / 2.0 * (1.0 + 1e-6) => Err(format!(
                "`inks.frequency` of {}: {lpi} lpi is too high for {dpi:.0} dpi, which screens at most {:.0} lpi",
                self.name,
                (dpi / 2.0).floor()
            )),
            _ => Ok(()),
        }
    }
}

/// `file.printInks`: the inks a job prints plates of, with the document's settings.
pub(super) fn print_inks(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "file.printInks";
    let doc = &s.doc()?.doc;
    let all = match p.get("allSpotsToProcess") {
        None | Some(Value::Null) => doc.inks.all_to_process,
        Some(_) => bool_opt(ID, p, "allSpotsToProcess", false)?,
    };
    let doc = super::color::with_all_spots(doc, all);
    let inks: Vec<Value> = Separation::parse(ID, &json!({"colorMode": "separations"}))?
        .inks(ID, &doc)?
        .into_iter()
        .map(|ink| {
            let kind = match ink.kind {
                InkKind::Process(_) => "process",
                InkKind::Spot => "spot",
                InkKind::Other => "other",
            };
            json!({
                "name": ink.name, "kind": kind, "print": ink.print, "plate": ink.plate,
                "frequency": ink.frequency, "angle": ink.angle, "defaultAngle": default_angle(ink.kind),
            })
        })
        .collect();
    Ok(json!({"inks": inks, "allSpotsToProcess": all}))
}

/// Whether `settings` make the PDF of a job RGB, which keeps neither spot inks, K nor overprint: a
/// conversion into sRGB, or PDF/A.
fn makes_rgb(settings: &Map<String, Value>) -> bool {
    let output = |key: &str| settings.get("output").and_then(|output| output.get(key)).and_then(Value::as_str);
    let converts = output("conversion").is_some_and(|conversion| conversion != ColorConversion::None.id());
    (converts && output("destination").is_some_and(|name| name.trim() == cms::SRGB)) || is_pdfa(settings)
}

fn is_pdfa(settings: &Map<String, Value>) -> bool {
    settings.get("standard").and_then(Value::as_str).and_then(Standard::parse) == Some(Standard::PdfA2b)
}

/// Refuses settings that would make the PDF RGB before its pages are separated, for `mode`: its plates
/// would hold neither spot inks nor overprint, and K text would spread over all of them.
pub(super) fn check_keeps_inks(id: &str, p: &Value, mode: ColorMode) -> Result<()> {
    let settings = p.as_object().filter(|settings| makes_rgb(settings));
    let Some(settings) = settings else { return Ok(()) };
    // PDF/X leaves the conversion into sRGB out.
    if settings.get("standard").and_then(Value::as_str).and_then(Standard::parse).is_some_and(Standard::is_pdfx) {
        return Ok(());
    }
    let plates = if mode == ColorMode::Separations { "`colorMode` `separations`" } else { "`simulateOverprint`" };
    let other = if is_pdfa(settings) { "`standard` `a2b`" } else { "`output.destination` sRGB" };
    Err(bad(id, format!("{plates} can't be used with {other}: the pages would be RGB before their plates are made, without spot inks and overprint")))
}

/// Said when a mode given for the job leaves out a stored setting that would make its plates RGB.
#[cfg(not(target_arch = "wasm32"))]
const LEFT_OUT: &str = "The saved conversion to RGB or PDF/A is left out: plates are made from the document's own inks";

/// The settings a print with the parameters `given` starts from: a preset's or the document's.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn base(s: &Session, given: &Value) -> Option<Map<String, Value>> {
    if let Some(preset) = given.get("preset").and_then(Value::as_str) {
        return crate::cmd::export::pdf_preset(preset).map(|preset| preset.0);
    }
    let stored = given.get("useDocumentSettings") == Some(&Value::Bool(true));
    let stored = s.doc().ok().filter(|_| stored)?.doc.settings.output.get(designcraft_doc::OutputKind::Print)?;
    Some(stored.0.clone())
}

/// [`LEFT_OUT`], when it is so for a job that prints with `params`, over the settings `base` it started from.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn left_out(base: Option<&Map<String, Value>>, params: &Value, settings: &Separation) -> Option<&'static str> {
    let plates = settings.pages != Pages::Composite;
    let kept = params.as_object().is_some_and(makes_rgb);
    (plates && !kept && base.is_some_and(makes_rgb)).then_some(LEFT_OUT)
}

/// Makes stored settings `base` ready for the job's own keys `given` to merge over them, where the
/// job prints in `mode`:
/// - stored film settings and Simulate Overprint that this mode refuses belong to the mode they were stored with; a stored
///   `asBitmap` stays for the command to refuse, as with Composite CMYK;
/// - when the job gives the choice to print from plates, it replaces a stored conversion to RGB or PDF/A,
///   which would leave the plates without their inks.
///
/// Keys of `given` stay for the command to refuse.
pub(super) fn settle_stored(base: &mut Map<String, Value>, given: &Map<String, Value>, mode: ColorMode) {
    let proof = given.get("separationsOutput").or_else(|| base.get("separationsOutput")).and_then(Value::as_str) == Some("proof");
    let film = match mode {
        ColorMode::Gray => true,
        ColorMode::Separations => !proof,
        ColorMode::Unchanged | ColorMode::Rgb | ColorMode::Cmyk => false,
    };
    if !film {
        base.remove("flip");
        base.remove("negative");
    }
    if matches!(mode, ColorMode::Unchanged | ColorMode::Separations) {
        base.remove("simulateOverprint");
    }
    let separates = mode == ColorMode::Separations && given.get("colorMode").is_some_and(|v| !v.is_null());
    let overprints = mode != ColorMode::Unchanged && given.get("simulateOverprint") == Some(&Value::Bool(true));
    if (separates || overprints) && makes_rgb(base) {
        if let Some(Value::Object(output)) = base.get_mut("output") {
            output.remove("conversion");
            output.remove("destination");
        }
        if is_pdfa(base) {
            base.remove("standard");
        }
    }
}
