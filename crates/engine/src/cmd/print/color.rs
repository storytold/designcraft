//! How a print job's colours reach the printer: `colorMode` (with the older `grayscale`),
//! `colorManagement` and `textAsBlack`.
//!
//! Every conversion happens in the PDF the job sends, so a mode works on any printer. Reading the
//! keys loads no profile and changes nothing in the document.

use std::sync::Arc;

use designcraft_color::cms::{self, ProfileKind};
use designcraft_doc::Document;
use designcraft_pdf::{ColorConversion, DOCUMENT_CMYK, OutputSettings, Standard};
use serde_json::{Map, Value, json};

use super::bool_opt;
use crate::cmd::{bad, export, str_param};
use crate::{EngineError, Result};

#[cfg(not(target_arch = "wasm32"))]
mod send;
mod sent;
#[cfg(test)]
mod tests;

pub use sent::{PageColors, Pictures, SentColors};

/// Said in the job's warnings and in the Print dialog when DesignCraft converts the colours.
pub const DOUBLE_CONVERSION: &str =
    "DesignCraft converts the colors. Turn off color management in the printer's own settings, or colors are converted twice.";
/// The job warning for an `output.destination` nothing converts into.
const IDLE_DESTINATION: &str = "`output.destination` has no effect without `output.conversion`.";
/// The job warning for grey pages.
const GRAY_PAGES: &str = "Composite Gray prints each page as an image, placed graphics included.";

/// The warning for plates of pages that a transparency flattener goes over first.
const FLATTENED_INKS: &str =
    "The transparency flattener makes pictures of transparent areas: spot inks in them print as process colors, and overprinting there is lost.";
/// The job warning for a PDF standard on pages that are sent as pictures: the file is made of the pictures, whatever made
/// them.
const STANDARD_LOST: &str = "Pages are sent as pictures, which don't keep the PDF standard.";

/// `colorMode`: what the sent pages' colours are written as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ColorMode {
    /// As Export PDF writes them with the job's `output`.
    #[default]
    Unchanged,
    /// Grey pages.
    Gray,
    /// Every colour but those in placed PDFs and SVGs as sRGB.
    Rgb,
    /// Every colour but those in placed PDFs and SVGs as CMYK in the printer profile.
    Cmyk,
    /// A page for each ink's plate, or a proof of the plates.
    Separations,
}

impl ColorMode {
    const ALL: [Self; 5] = [Self::Unchanged, Self::Gray, Self::Rgb, Self::Cmyk, Self::Separations];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Unchanged => "unchanged",
            Self::Gray => "gray",
            Self::Rgb => "rgb",
            Self::Cmyk => "cmyk",
            Self::Separations => "separations",
        }
    }

    /// The mode `p` asks for as command `id`: `colorMode`, else grey for `grayscale: true`, else
    /// unchanged. `grayscale: true` beside another mode is refused.
    pub(crate) fn resolve(id: &str, p: &Value) -> Result<Self> {
        let grayscale = bool_opt(id, p, "grayscale", false)?;
        let mode = match p.get("colorMode") {
            None | Some(Value::Null) => return Ok(if grayscale { Self::Gray } else { Self::Unchanged }),
            Some(Value::String(s)) if s == "inRipSeparations" => return Err(bad(id, "In-RIP separations aren't available in this build")),
            Some(v) => v
                .as_str()
                .and_then(|s| Self::ALL.into_iter().find(|m| m.id() == s))
                .ok_or_else(|| bad(id, format!("`colorMode` is one of {}, not {v}", Self::ALL.map(Self::id).join(", "))))?,
        };
        if grayscale && mode != Self::Gray {
            return Err(bad(id, "`grayscale` and `colorMode` disagree: use `colorMode`"));
        }
        // A booklet is written without these conversions.
        if id == "file.printBooklet" && !matches!(mode, Self::Unchanged | Self::Gray) {
            return Err(bad(id, format!("`colorMode` `{}` isn't available for booklets: use unchanged or gray", mode.id())));
        }
        Ok(mode)
    }

    /// Whether every colour converts into one destination, as an `output` conversion does.
    fn converts(self) -> bool {
        matches!(self, Self::Rgb | Self::Cmyk)
    }

    /// Asks the driver for this mode: nothing for unchanged colours, which keeps the queue's own
    /// choice. Plates are grey pages, a `proof` of them is in colour.
    pub(crate) fn request(self, job: &mut craft_print::Job, proof: bool) {
        match self {
            Self::Unchanged => {}
            Self::Separations if proof => job.set_output_color(Some(craft_print::OutputColor::Color)),
            Self::Gray | Self::Separations => job.set_output_color(Some(craft_print::OutputColor::Monochrome)),
            Self::Rgb | Self::Cmyk => job.set_output_color(Some(craft_print::OutputColor::Color)),
        }
    }
}

/// `colorManagement.handling`: who converts the colours for the printer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Handling {
    /// DesignCraft, into the printer profile.
    #[default]
    App,
    /// The printer: colours go out in the document's own spaces.
    Printer,
}

impl Handling {
    fn id(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Printer => "printer",
        }
    }
}

/// The colour settings of one print job, read and checked together.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ColorPlan {
    pub(crate) mode: ColorMode,
    pub(crate) handling: Handling,
    pub(crate) text_as_black: bool,
    /// The printer profile by name; `None` is the document's CMYK, and sRGB for RGB.
    profile: Option<String>,
    /// The mode's own colours keep their numbers.
    pub(crate) preserve: bool,
    /// What the file the job sends holds.
    pub(crate) sent: SentColors,
    /// `output` names a destination that nothing converts into.
    idle_destination: bool,
    /// The job's All Spots to Process; `None` takes the document's.
    all_spots: Option<bool>,
    /// The pages are made from plates, so the PDF keeps its inks and overprint until then.
    from_plates: bool,
    /// Transparent areas of those pages become RGB pictures before their plates are made.
    loses_inks: bool,
    /// The job's PDF standard is not the sent file's.
    standard_lost: bool,
}

impl ColorPlan {
    /// The plan `p` asks for as command `id`. Checked in this order, so the first refusal is the
    /// setting to change first: the mode, the standard, the handling, the profile, `output`. `output`
    /// is checked as it is given, before [`Self::apply`] writes the mode's conversion into it.
    pub(crate) fn parse(id: &str, p: &Value) -> Result<Self> {
        let mode = ColorMode::resolve(id, p)?;
        // The export leaves out a conversion its standard can't hold. A print job that asks for one
        // is refused instead: the pages would print in the other colours.
        match str_param(p, "standard").and_then(Standard::parse) {
            Some(Standard::PdfA2b) if mode == ColorMode::Cmyk => {
                return Err(bad(id, "`colorMode` `cmyk` can't be used with PDF/A: PDF/A exports are RGB"));
            }
            Some(s) if s.is_pdfx() && mode == ColorMode::Rgb => {
                return Err(bad(id, "`colorMode` `rgb` can't be used with PDF/X: PDF/X output is CMYK"));
            }
            _ => {}
        }
        let text_as_black = bool_opt(id, p, "textAsBlack", false)?;
        let none = Map::new();
        let management = match p.get("colorManagement") {
            None | Some(Value::Null) => &none,
            Some(Value::Object(m)) => m,
            Some(v) => return Err(bad(id, format!("bad `colorManagement`: {v} (an object with handling, profile, preserveRgb and preserveCmyk)"))),
        };
        const KEYS: [&str; 4] = ["handling", "profile", "preserveRgb", "preserveCmyk"];
        if let Some(k) = management.keys().find(|k| !KEYS.contains(&k.as_str())) {
            return Err(bad(id, format!("unknown `colorManagement.{k}` (one of {})", KEYS.join(", "))));
        }
        let handling = match management.get("handling") {
            None | Some(Value::Null) => Handling::App,
            Some(v) => [Handling::App, Handling::Printer]
                .into_iter()
                .find(|h| Some(h.id()) == v.as_str())
                .ok_or_else(|| bad(id, format!("`colorManagement.handling` is one of app, printer, not {v}")))?,
        };
        let profile = match management.get("profile") {
            None | Some(Value::Null) => None,
            Some(Value::String(name)) => Some(name.trim()).filter(|n| !n.is_empty()),
            Some(v) => return Err(bad(id, format!("`colorManagement.profile` must be a profile name, not {v}"))),
        };
        let mut preserve = [false; 2];
        for (on, key) in preserve.iter_mut().zip(["preserveRgb", "preserveCmyk"]) {
            *on = match management.get(key) {
                None | Some(Value::Null) => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return Err(bad(id, format!("`colorManagement.{key}` must be a boolean"))),
            };
            if *on && handling == Handling::Printer {
                return Err(bad(id, format!("`colorManagement.{key}` needs colour handling by DesignCraft (`handling` app)")));
            }
        }
        if let Some(name) = profile {
            check_profile(id, name, mode, handling)?;
        }
        let settings = export::output_param(id, p)?;
        let output = Conversion::of(p);
        if mode.converts() && (output.converts || output.destination) {
            return Err(two_conversions(id, mode));
        }
        let [preserve_rgb, preserve_cmyk] = preserve;
        let preserve = match mode {
            ColorMode::Rgb => preserve_rgb,
            ColorMode::Cmyk => preserve_cmyk,
            ColorMode::Unchanged | ColorMode::Gray | ColorMode::Separations => false,
        };
        let settings = mode_output(mode, profile, preserve).unwrap_or(settings);
        let standard = str_param(p, "standard").and_then(Standard::parse).unwrap_or_default();
        let sent = SentColors::of(standard, &settings, mode, pictures(id, p, mode)?);
        if handling == Handling::Printer && sent.rules_printer_out() {
            let by = match standard {
                _ if sent.by_output => "`output.conversion`, which converts the colours before the printer gets them",
                Standard::PdfA2b => "`standard` `a2b`, which writes every colour as RGB",
                _ => "`standard` `x1a`, which writes every colour as CMYK",
            };
            return Err(bad(id, format!("`colorManagement.handling` `printer` can't be used with {by}")));
        }
        let all_spots = match p.get("allSpotsToProcess") {
            None | Some(Value::Null) => None,
            Some(_) => Some(bool_opt(id, p, "allSpotsToProcess", false)?),
        };
        let from_plates = mode == ColorMode::Separations || bool_opt(id, p, "simulateOverprint", false)?;
        if from_plates {
            super::separation::check_keeps_inks(id, p, mode)?;
        }
        // PDF/X-1a is flattened in its inks.
        let flattened = p.get("flatten").is_some_and(|v| !matches!(v, Value::Null | Value::Bool(false)));
        let loses_inks = from_plates && flattened && str_param(p, "standard").and_then(Standard::parse) != Some(Standard::PdfX1a);
        let standard_lost = standard != Standard::None && sent.pictures.is_some();
        Ok(Self {
            mode,
            handling,
            text_as_black,
            profile: profile.map(str::to_string),
            preserve,
            sent,
            idle_destination: output.destination && !output.converts,
            all_spots,
            from_plates,
            loses_inks,
            standard_lost,
        })
    }

    /// The CMYK profile a picture of the plates is written in, and whether the press's numbers stay
    /// as they are: when asked for, and when both are the same profile.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn plates_into(&self, doc: &Document) -> Option<(&str, bool)> {
        let name = (self.mode == ColorMode::Cmyk).then(|| self.profile.as_deref().unwrap_or(DOCUMENT_CMYK))?;
        let own = cms::for_document(&doc.color_profiles).settings().cmyk.clone();
        let same = name == DOCUMENT_CMYK || cms::same_profile(ProfileKind::Cmyk, name, &own) == Some(true);
        Some((name, same || self.preserve))
    }

    /// Whether the job is Composite CMYK whose pages aren't made from plates: every spot ink prints as process colour.
    fn composite_cmyk(&self) -> bool {
        self.mode == ColorMode::Cmyk && !self.from_plates
    }

    /// The job's own `allSpotsToProcess`, where it decides anything.
    pub(super) fn own_all_spots(&self) -> Option<bool> {
        self.all_spots.filter(|_| !self.composite_cmyk())
    }

    /// Whether [`Self::warnings`] says that the job loses its PDF standard.
    pub(super) fn standard_lost(&self) -> bool {
        self.standard_lost
    }

    /// Whether every spot ink of `doc` prints as process colour in this job's plates.
    pub(super) fn all_spots(&self, doc: &Document) -> bool {
        self.all_spots.unwrap_or(doc.inks.all_to_process)
    }

    /// `p` with the mode's conversion in `output`, whose other members stay. Pages made from plates are
    /// converted after that, from the document's inks.
    pub(crate) fn apply(&self, p: &Value) -> Value {
        let mut p = p.clone();
        let Some(own) = mode_output(self.mode, self.profile.as_deref(), self.preserve).filter(|_| !self.from_plates) else { return p };
        let Some(params) = p.as_object_mut() else { return p };
        let output = params.entry("output").or_insert(Value::Null);
        if output.is_null() {
            *output = json!({});
        }
        if let Value::Object(output) = output {
            output.insert("conversion".into(), json!(own.conversion.id()));
            output.insert("destination".into(), json!(own.destination));
        }
        p
    }

    /// What the user should know about this job's colours before the pages are made.
    pub(crate) fn warnings(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.converts_twice() {
            out.push(DOUBLE_CONVERSION);
        }
        if self.mode == ColorMode::Gray {
            out.push(GRAY_PAGES);
        }
        if self.loses_inks {
            out.push(FLATTENED_INKS);
        }
        if self.standard_lost {
            out.push(STANDARD_LOST);
        }
        out.extend(self.idle_destination());
        out
    }

    /// The warning for an `output.destination` that nothing converts into, printed or not.
    pub(crate) fn idle_destination(&self) -> Option<&'static str> {
        self.idle_destination.then_some(IDLE_DESTINATION)
    }

    /// Whether DesignCraft converts the colours, so a printer that manages colour would convert
    /// them again.
    fn converts_twice(&self) -> bool {
        self.handling == Handling::App && self.sent.converted()
    }
}

/// What the pages of a job in `mode` are made into pictures of, if they are.
fn pictures(id: &str, p: &Value, mode: ColorMode) -> Result<Option<Pictures>> {
    let overprint = bool_opt(id, p, "simulateOverprint", false)?;
    let bitmap = bool_opt(id, p, "asBitmap", false)?;
    Ok(match mode {
        ColorMode::Separations if super::separation::asks_for_proof(id, p)? => Some(Pictures::Proof),
        ColorMode::Separations => Some(Pictures::Plates),
        ColorMode::Gray => Some(Pictures::Gray),
        ColorMode::Cmyk if overprint => Some(Pictures::Cmyk),
        ColorMode::Unchanged | ColorMode::Rgb | ColorMode::Cmyk => (overprint || bitmap).then_some(Pictures::Rgb),
    })
}

/// The Output conversion a mode stands for, into printer profile `profile`; `None` when the job's own
/// `output` applies.
fn mode_output(mode: ColorMode, profile: Option<&str>, preserve: bool) -> Option<OutputSettings> {
    let conversion = if preserve { ColorConversion::PreserveNumbers } else { ColorConversion::Destination };
    let destination = match mode {
        ColorMode::Unchanged | ColorMode::Gray | ColorMode::Separations => return None,
        ColorMode::Rgb => cms::SRGB,
        ColorMode::Cmyk => profile.unwrap_or(DOCUMENT_CMYK),
    };
    Some(OutputSettings { conversion, destination: destination.to_string(), ..Default::default() })
}

/// What a job's `output` says about the conversion a converting `colorMode` makes too.
struct Conversion {
    /// `conversion` is there, whatever it says.
    given: bool,
    /// It isn't `none`.
    converts: bool,
    /// `destination` names one; blank is the default.
    destination: bool,
}

impl Conversion {
    fn of(p: &Value) -> Self {
        let member = |key: &str| p.get("output").and_then(|o| o.get(key)).filter(|v| !v.is_null());
        let conversion = member("conversion");
        Self {
            given: conversion.is_some(),
            converts: conversion.is_some_and(|v| *v != ColorConversion::None.id()),
            destination: member("destination").is_some_and(|v| v.as_str().is_none_or(|name| !name.trim().is_empty())),
        }
    }
}

/// The refusal of a job that says twice what its colours convert into.
fn two_conversions(id: &str, mode: ColorMode) -> EngineError {
    let instead = if mode == ColorMode::Cmyk {
        "choose the profile with `colorManagement.profile`, or give `output.conversion` without the mode"
    } else {
        "give `output.conversion` without the mode to convert into another profile"
    };
    bad(id, format!("`output.conversion` and `output.destination` can't be used with `colorMode` `{}`: {instead}", mode.id()))
}

/// `doc` with All Spots to Process `on`.
pub(super) fn with_all_spots(doc: &Arc<Document>, on: bool) -> Arc<Document> {
    let mut doc = doc.clone();
    if doc.inks.all_to_process != on {
        Arc::make_mut(&mut doc).inks.all_to_process = on;
    }
    doc
}

/// Refuses printer profile `name` where `mode` can't print into it.
fn check_profile(id: &str, name: &str, mode: ColorMode, handling: Handling) -> Result<()> {
    if handling == Handling::Printer {
        return Err(bad(id, "`colorManagement.profile` needs colour handling by DesignCraft (`handling` app)"));
    }
    if !matches!(mode, ColorMode::Rgb | ColorMode::Cmyk) {
        return Err(bad(id, "`colorManagement.profile` needs `colorMode` rgb or cmyk"));
    }
    // The document's CMYK by the name Output gives it.
    let kind = if name == DOCUMENT_CMYK { Some(ProfileKind::Cmyk) } else { cms::profiles().into_iter().find(|i| i.name == name).map(|i| i.kind) };
    let refuse = |why: &str| Err(bad(id, format!("`colorManagement.profile` `{name}` {why}")));
    match (mode, kind) {
        (_, None) => refuse("isn't a profile the colour settings know (load it with color.loadProfile first)"),
        (ColorMode::Cmyk, Some(ProfileKind::Cmyk)) => Ok(()),
        (ColorMode::Cmyk, Some(_)) => refuse("isn't a CMYK profile; Composite CMYK needs one"),
        (_, Some(ProfileKind::Cmyk)) => refuse("is a CMYK profile; Composite RGB needs sRGB"),
        (_, Some(_)) if name == cms::SRGB => Ok(()),
        _ => refuse("can't be printed into: Composite RGB writes sRGB"),
    }
}

/// Refuses the colour settings in `p` that `file.print` would refuse, for the Print dialog.
pub fn check_print_colors(p: &Value) -> Result<()> {
    ColorPlan::parse("file.print", p).map(drop)
}

/// What a job with the print parameters `p` sends, for the Print dialog's notes. A setting the job would
/// be refused for counts as left out; [`check_print_colors`] says the refusal.
pub fn print_sent_colors(p: &Value) -> SentColors {
    const ID: &str = "file.print";
    let mode = ColorMode::resolve(ID, p).unwrap_or_default();
    let profile = p.get("colorManagement").and_then(|m| str_param(m, "profile")).filter(|name| !name.trim().is_empty());
    let settings = mode_output(mode, profile, false).or_else(|| export::output_param(ID, p).ok()).unwrap_or_default();
    let standard = str_param(p, "standard").and_then(Standard::parse).unwrap_or_default();
    SentColors::of(standard, &settings, mode, pictures(ID, p, mode).unwrap_or_default())
}

/// `file.printProfiles`: the printer profiles each composite mode takes.
pub(super) fn profiles() -> Value {
    let cmyk: Vec<String> = cms::profiles().into_iter().filter(|p| p.kind == ProfileKind::Cmyk).map(|p| p.name).collect();
    json!({"rgb": [cms::SRGB], "cmyk": cmyk})
}

/// The job's own keys `given` without an `output.destination` that is blank, which is the same as not
/// given: it leaves a stored destination alone.
pub(crate) fn without_blank_destination(given: &Map<String, Value>) -> Map<String, Value> {
    let mut given = given.clone();
    if let Some(Value::Object(output)) = given.get_mut("output")
        && output.get("destination").and_then(Value::as_str).is_some_and(|name| name.trim().is_empty())
    {
        output.remove("destination");
    }
    given
}

/// Makes stored `file.print` settings `base` ready for the job's own keys `given` to merge over them as
/// command `id`, so that what the job chooses replaces what was stored for the same choice instead of
/// standing beside it. `colorMode`, `grayscale` and `output`'s conversion are one choice:
/// - a given `colorMode` replaces the stored mode, and a converting one the stored conversion too;
/// - `grayscale: true` replaces the stored mode, `grayscale: false` only takes grey away;
/// - a given `output.conversion`, without a mode beside it, replaces a stored converting mode. A given
///   `output.destination` doesn't choose a conversion: alone over a stored converting mode it is
///   refused, but not for a booklet, which leaves that mode out.
///
/// A printer profile belongs to the mode it was stored with, and with `handling: "printer"` given the
/// stored profile and preserve choices don't apply. Flip, Negative and Simulate Overprint belong to the
/// modes that take them, and a stored conversion to RGB gives way to pages made from plates
/// ([`super::separation::settle_stored`]). Keys of `given` that disagree with each other stay as they
/// are, for the command to refuse.
pub(crate) fn settle_stored(id: &str, base: &mut Map<String, Value>, given: &Map<String, Value>) -> Result<()> {
    let before = choice(base);
    let to_gray = given.get("grayscale") == Some(&Value::Bool(true));
    let output = Conversion::of(&Value::Object(given.clone()));
    if !given.contains_key("colorMode")
        && !to_gray
        && let Some(mode) = before.filter(|mode| mode.converts())
    {
        if output.given {
            base.remove("colorMode");
        } else if output.destination && id != "file.printBooklet" {
            return Err(two_conversions(id, mode));
        }
    }
    if given.contains_key("colorMode") {
        base.remove("grayscale");
    }
    let not_gray = matches!(given.get("grayscale"), Some(Value::Bool(false) | Value::Null)) && before == Some(ColorMode::Gray);
    if to_gray || not_gray {
        base.remove("colorMode");
    }
    let mut after = base.clone();
    for key in ["colorMode", "grayscale"] {
        if let Some(v) = given.get(key) {
            after.insert(key.into(), v.clone());
        }
    }
    let after = choice(&after);
    if given.contains_key("colorMode")
        && after.is_some_and(ColorMode::converts)
        && let Some(Value::Object(output)) = base.get_mut("output")
    {
        output.remove("conversion");
        output.remove("destination");
    }
    let to_printer = given.get("colorManagement").and_then(|m| m.get("handling")).and_then(Value::as_str) == Some("printer");
    if let Some(Value::Object(management)) = base.get_mut("colorManagement") {
        if before != after || to_printer {
            management.remove("profile");
        }
        if to_printer {
            management.remove("preserveRgb");
            management.remove("preserveCmyk");
        }
    }
    if let Some(mode) = after {
        super::separation::settle_stored(base, given, mode);
    }
    Ok(())
}

/// The colour mode `keys` name, `None` when they are refused.
fn choice(keys: &Map<String, Value>) -> Option<ColorMode> {
    let pick = |key: &str| (key.to_string(), keys.get(key).cloned().unwrap_or(Value::Null));
    ColorMode::resolve("file.print", &Value::Object(["colorMode", "grayscale"].map(pick).into_iter().collect())).ok()
}
