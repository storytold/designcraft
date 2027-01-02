//! The pages of a print made from plates: a page for each plate, or a picture of the page as its
//! plates print it.
//!
//! craft-prepress separates a page of the job's PDF in bands of rows, and a [`PageSink`] turns
//! each band into rows of the pages that are sent. No page is ever held whole: at 2400 dpi one
//! plate is hundreds of megabytes.

use std::ops::ControlFlow;

use craft_cms::Intent;
use craft_prepress::{Band, CmsConversion, Ink, InkId, InkSet, MAX_BANDED_PIXELS, Options, Output, Plates, Spot};
use designcraft_color::cms;
use designcraft_doc::Document;
use designcraft_geom::BezPath;
use designcraft_pdf::inks::InkKind;
use designcraft_pdf::{DOCUMENT_CMYK, Mirror, PageSheet, PdfOptions, RasterBudget, RasterPdf, RasterRows, RasterSpace, Stamp};
use serde_json::{Value, json};

use super::super::color::ColorMode;
use super::super::grayscale::{luma, page_name};
use super::{Film, JobInk, PIXELS_PER_CELL, Pages, SEPARATED_AT, Separation, same_ink};
use crate::halftone::Screen;
use crate::separations::{lowered, printing_condition};

/// A refusal in plain text; the command that asked puts its name to it.
type Result<T> = std::result::Result<T, String>;

/// The pages made for one job.
pub(crate) struct Made {
    /// `None` when no page has ink on a plate that prints.
    pub(crate) pdf: Option<Vec<u8>>,
    /// How many pages `pdf` has.
    pub(crate) pages: usize,
    /// For each page of `pdf`, the index of the job's page it was made of.
    pub(crate) sources: Vec<usize>,
    /// What `file.print` reports of each page of the job, for plates and proofs.
    pub(crate) reports: Vec<Value>,
    pub(crate) warnings: Vec<String>,
}

/// The plates of one page.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct PagePlates {
    /// The plates that print, in order.
    pub(super) plates: Vec<(InkId, JobInk)>,
    /// The inks that would print but aren't on the page.
    pub(super) absent: Vec<String>,
}

impl PagePlates {
    /// The plates of a page that paints the inks `found`, for a job with `settings` and the inks `inks`:
    /// those in their order, then the page's other inks in the order they are painted.
    pub(super) fn new(doc: &Document, settings: &Separation, inks: &[JobInk], found: &InkSet) -> Self {
        let is = |ink: &JobInk, on_page: &Ink| on_page.is_spot() != matches!(ink.kind, InkKind::Process(_)) && same_ink(&ink.name, on_page.name());
        let mut out = Self::default();
        let mut listed = Vec::new();
        for ink in inks.iter().filter(|ink| ink.own_plate()) {
            let at = found.iter().find(|(_, on_page)| is(ink, on_page)).map(|(id, _)| id);
            listed.extend(at);
            match at {
                Some(id) if ink.print => out.plates.push((id, ink.clone())),
                None if ink.print => out.absent.push(ink.name.clone()),
                _ => {}
            }
        }
        for (id, on_page) in found.iter().filter(|(id, on_page)| on_page.is_spot() && !listed.contains(id)) {
            let ink = inks.iter().find(|ink| is(ink, on_page)).cloned();
            let ink = ink.unwrap_or_else(|| settings.unlisted(doc, on_page.name()));
            if ink.print {
                out.plates.push((id, ink));
            }
        }
        out
    }
}

/// Makes the pages of one job.
pub(crate) struct PlateMaker<'a> {
    pub(crate) doc: &'a Document,
    pub(crate) settings: &'a Separation,
    pub(crate) inks: &'a [JobInk],
    /// The CMYK destination of Composite CMYK, and whether the press's numbers stay as they are.
    pub(crate) destination: Option<(&'a str, bool)>,
    /// How the PDF of the job is exported, but for its pages: where the names of its inks go.
    pub(crate) opts: &'a PdfOptions,
    /// What the pages' compressed data counts towards.
    pub(crate) budget: &'a RasterBudget,
}

impl PlateMaker<'_> {
    /// The pages for those of `pdf`, which are `sheets` and which `names` names, in a PDF titled `title`.
    pub(crate) fn make(&self, pdf: &[u8], title: &str, names: &[String], sheets: &[PageSheet]) -> Result<Made> {
        let sizes = designcraft_render::PrintPages::open(pdf).map_err(|e| format!("cannot read print pages: {e}"))?.sizes();
        let (fallback, _) = printing_condition(&cms::for_document(&self.doc.color_profiles));
        let options = Options { overprint: true, fallback };
        let mut out = RasterPdf::default();
        let (mut reports, mut warnings, mut sources) = (Vec::new(), Vec::new(), Vec::new());
        for (index, points) in sizes.into_iter().enumerate() {
            let name = page_name(names, index);
            let mut sink = PageSink::new(self, press(pdf, index, &options)?);
            // Bands reach the sink from the top down and unscreened. A step that changes them, as
            // trapping does, goes between: it may hold bands back, if it hands on every one, in
            // order, before `finish`.
            let mut sunk = Ok(());
            craft_prepress::plates_in_bands(pdf, index, filling_dpi(self.settings.dpi), &options, |band| {
                sunk = sink.band(&band);
                if sunk.is_ok() { ControlFlow::Continue(()) } else { ControlFlow::Break(()) }
            })
            .map_err(|e| format!("page {name} can't be separated: {e}"))?;
            sunk.map_err(|e| format!("page {name}: {e}"))?;
            let done = sink.finish(&mut out, points, sheets.get(index)).map_err(|e| format!("page {name}: {e}"))?;
            sources.resize(out.pages(), index);
            for warning in done.warnings {
                let warning = format!("page {name} {warning}");
                if !warnings.contains(&warning) {
                    warnings.push(warning);
                }
            }
            if let Some(mut report) = done.report {
                report["page"] = json!(name);
                reports.push(report);
            }
        }
        let pages = out.pages();
        let pdf = if pages == 0 { None } else { Some(out.finish(title).map_err(|e| e.to_string())?) };
        Ok(Made { pdf, pages, sources, reports, warnings })
    }
}

/// The resolution to ask craft-prepress for, to get plates of `dpi` that a page is filled with. It works in `f32`
/// and rounds a page's sides down to whole pixels, which takes a row from a side that comes out a hair short of a
/// whole number (216 pt at 150 dpi: 449.99997): the rows left would be stretched over the page, up to a pixel off
/// at its foot. The next `f32` up is past that error.
pub(in crate::cmd::print) fn filling_dpi(dpi: f64) -> f32 {
    (dpi as f32).next_up()
}

/// The press page `index` of `pdf` is separated for.
fn press(pdf: &[u8], index: usize, options: &Options) -> Result<CmsConversion> {
    let profile = craft_prepress::press_profile(pdf, index, options).map_err(|e| e.to_string())?;
    profile.map_or_else(|| Ok(CmsConversion::fogra39()), |profile| CmsConversion::from_profile(profile).map_err(|e| e.to_string()))
}

/// One plate while its rows arrive.
struct PlateRows {
    id: InkId,
    ink: JobInk,
    /// The halftone, for an ink with a frequency.
    screen: Option<Screen>,
    /// The plate's page; none for a proof, which shows its plates together.
    rows: Option<RasterRows>,
    /// Whether any row so far has ink.
    inked: bool,
}

/// What the first band says of the whole page.
struct Page {
    dpi: f64,
    height: u32,
    plates: Vec<PlateRows>,
    absent: Vec<String>,
    unseparated: Vec<String>,
    /// The picture of all plates, and which of them it shows by [`InkId::index`].
    picture: Option<(RasterRows, Vec<bool>, Mixer)>,
}

/// Turns the bands of one page into pages of the job.
pub(super) struct PageSink<'a> {
    maker: &'a PlateMaker<'a>,
    press: Option<CmsConversion>,
    page: Option<Page>,
    /// The next row, from the top.
    next: u32,
}

/// What became of a page.
pub(super) struct Finished {
    /// Without `page`, the page's name.
    pub(super) report: Option<Value>,
    /// Each to be read after "page N".
    pub(super) warnings: Vec<String>,
}

impl<'a> PageSink<'a> {
    pub(super) fn new(maker: &'a PlateMaker<'a>, press: CmsConversion) -> Self {
        Self { maker, press: Some(press), page: None, next: 0 }
    }

    fn open(&mut self, band: &Band) -> Result<Page> {
        let Separation { pages, film, mode, .. } = *self.maker.settings;
        let plates = &band.plates;
        let PagePlates { plates: printed, absent } = match pages {
            Pages::Plates | Pages::Proof => PagePlates::new(self.maker.doc, self.maker.settings, self.maker.inks, &plates.inks),
            Pages::Composite | Pages::Overprint => PagePlates::default(),
        };
        let budget = self.maker.budget;
        let raster = |space| RasterRows::new(plates.width, space, budget).map_err(|e| e.to_string());
        let picture = match pages {
            Pages::Composite | Pages::Plates => None,
            Pages::Proof | Pages::Overprint => {
                let shown = plates.inks.iter().map(|(id, _)| pages == Pages::Overprint || printed.iter().any(|(on, _)| *on == id)).collect();
                let press = self.press.take().ok_or("the page has no printing condition")?;
                let mode = if pages == Pages::Proof { ColorMode::Rgb } else { mode };
                let mixer = Mixer::new(mode, film, press, &plates.inks, self.maker.destination)?;
                Some((raster(mixer.space())?, shown, mixer))
            }
        };
        let plates_open = printed
            .into_iter()
            .map(|(id, ink)| {
                let own_page = pages == Pages::Plates;
                let screen = match ink.frequency.filter(|_| own_page) {
                    Some(lpi) => {
                        ink.check_screen(f64::from(plates.dpi)).map_err(|why| format!("{why}. {SEPARATED_AT}"))?;
                        Some(Screen::new(plates.dpi, lpi, ink.angle).map_err(|e| format!("{}: {e}", ink.name))?)
                    }
                    None => None,
                };
                let space = if screen.is_some() { RasterSpace::Bilevel } else { RasterSpace::Gray };
                let rows = if own_page { Some(raster(space)?) } else { None };
                Ok(PlateRows { id, ink, screen, rows, inked: false })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Page {
            dpi: f64::from(plates.dpi),
            height: band.page_height,
            plates: plates_open,
            absent,
            unseparated: plates.unseparated.clone(),
            picture,
        })
    }

    /// Takes the page's next rows, which start where the last band ended.
    pub(super) fn band(&mut self, band: &Band) -> Result<()> {
        if band.top != self.next {
            return Err(format!("plate rows from {} came where row {} was due", band.top, self.next));
        }
        let mut page = match self.page.take() {
            Some(page) => page,
            None => self.open(band)?,
        };
        let negative = self.maker.settings.film.negative;
        for plate in &mut page.plates {
            let tints = band.plates.plane(plate.id).ok_or_else(|| format!("the {} plate is missing", plate.ink.name))?;
            plate.inked |= tints.iter().any(|tint| *tint > 0);
            let Some(rows) = &mut plate.rows else { continue };
            // Ink is black on a positive, whose samples are the paper left uncovered.
            let samples = match plate.screen {
                Some(screen) => screen.band(band, plate.id).map_err(|e| format!("{}: {e}", plate.ink.name))?.bits,
                None => tints.to_vec(),
            };
            let samples: Vec<u8> = if negative { samples } else { samples.into_iter().map(|v| !v).collect() };
            rows.push(&samples).map_err(|e| e.to_string())?;
        }
        if let Some((rows, shown, mixer)) = &mut page.picture {
            rows.push(&mixer.mix(&band.plates, shown)?).map_err(|e| e.to_string())?;
        }
        self.next = self.next.saturating_add(band.plates.height);
        self.page = Some(page);
        Ok(())
    }

    /// Adds the page's pages of `points` to `out`: nothing where no printing plate has ink. A
    /// picture with every ink is added also when it is blank. The page information of `sheet`, the page, names each
    /// plate's ink.
    pub(super) fn finish(self, out: &mut RasterPdf, points: (f64, f64), sheet: Option<&PageSheet>) -> Result<Finished> {
        let Some(page) = self.page.filter(|page| page.height == self.next) else {
            return Err("some of the page's rows were not separated".into());
        };
        let Separation { pages, film, dpi, .. } = *self.maker.settings;
        let mut warnings = Vec::new();
        warnings.extend(lowered(page.dpi as f32, dpi as f32, &format!("the {dpi} dpi asked for"), "page", MAX_BANDED_PIXELS, "across"));
        if !page.unseparated.is_empty() {
            let count = page.unseparated.len();
            let (inks, were) = if count == 1 { ("ink", "was") } else { ("inks", "were") };
            let names = page.unseparated.join(", ");
            warnings.push(format!("has {count} {inks} past the {}-ink limit, which {were} not separated: {names}", craft_prepress::MAX_SPOT_INKS));
        }
        let mirror = Mirror { horizontal: film.horizontal, vertical: film.vertical };
        let mut add = |rows, name: Option<&BezPath>| {
            let stamp = name.map(|path| Stamp { path, negative: film.negative });
            out.page(points, rows, mirror, stamp).map_err(|e| e.to_string())
        };
        if pages == Pages::Overprint {
            if let Some((rows, ..)) = page.picture {
                add(rows, None)?;
            }
            return Ok(Finished { report: None, warnings });
        }
        let (mut plates, mut blank) = (Vec::new(), page.absent);
        for plate in page.plates {
            if !plate.inked {
                blank.push(plate.ink.name);
                continue;
            }
            let mut report = json!({"ink": plate.ink.name, "screened": plate.screen.is_some()});
            if let Some(lpi) = plate.ink.frequency.filter(|_| plate.screen.is_some()) {
                report["frequency"] = json!(lpi);
                report["angle"] = json!(plate.ink.angle);
                // Slack for a resolution that isn't a whole number in `f32`.
                if page.dpi / lpi < PIXELS_PER_CELL - 0.001 {
                    warnings.push(format!("has fewer than 17 grey levels at {lpi} lpi and {:.0} dpi", page.dpi));
                }
            }
            plates.push(report);
            if let Some(rows) = plate.rows {
                let name = sheet.and_then(|sheet| designcraft_pdf::ink_name(self.maker.opts, sheet, &plate.ink.name));
                add(rows, name.as_ref())?;
            }
        }
        if plates.is_empty() {
            warnings.push("has no ink on any printing plate".into());
        } else if let Some((rows, ..)) = page.picture {
            add(rows, None)?;
        }
        let dpi = (page.dpi * 10.0).round() / 10.0;
        Ok(Finished { report: Some(json!({"dpi": dpi, "plates": plates, "skippedBlank": blank.len(), "blank": blank})), warnings })
    }
}

/// Mixes the inks of plates as they print, in the colours of a composite.
enum Mixer {
    /// sRGB.
    Rgb(CmsConversion),
    /// The luma of sRGB, as Composite Gray's; inverted for a negative.
    Gray(CmsConversion, Film),
    /// CMYK of another device.
    Cmyk(Box<Output>),
    /// The press's own CMYK numbers, with each spot ink as the CMYK of its tints.
    Press(Vec<(InkId, Vec<[u8; 4]>)>),
}

impl Mixer {
    fn new(mode: ColorMode, film: Film, press: CmsConversion, inks: &InkSet, destination: Option<(&str, bool)>) -> Result<Self> {
        match mode {
            ColorMode::Rgb | ColorMode::Unchanged | ColorMode::Separations => return Ok(Self::Rgb(press)),
            ColorMode::Gray => return Ok(Self::Gray(press, film)),
            ColorMode::Cmyk => {}
        }
        // Device CMYK has no profile: its numbers are the press's.
        let (name, keep) = destination.unwrap_or((DOCUMENT_CMYK, true));
        let other = if keep { None } else { cms::profile_icc(name) };
        let into = other.as_deref().unwrap_or(press.profile());
        let output = Output::new(press.profile(), into, Intent::RelativeColorimetric, true).map_err(|e| format!("can't print into `{name}`: {e}"))?;
        Ok(if other.is_some() {
            Self::Cmyk(Box::new(output))
        } else {
            Self::Press(inks.spots().map(|(id, spot)| (id, ramp(spot, &output))).collect())
        })
    }

    fn space(&self) -> RasterSpace {
        match self {
            Self::Rgb(_) => RasterSpace::Rgb,
            Self::Gray(..) => RasterSpace::Gray,
            Self::Cmyk(_) | Self::Press(_) => RasterSpace::Cmyk,
        }
    }

    /// The samples of `plates` with the inks `shown` marks.
    fn mix(&self, plates: &Plates, shown: &[bool]) -> Result<Vec<u8>> {
        let samples = match self {
            Self::Rgb(press) => plates.composite(shown, press),
            Self::Gray(press, film) => {
                let mut gray: Vec<u8> = plates.composite(shown, press).as_chunks::<3>().0.iter().map(|&rgb| luma(rgb)).collect();
                // The page itself is mirrored, not its rows.
                Film { horizontal: false, vertical: false, ..*film }.apply(&mut gray, plates.width as usize);
                gray
            }
            Self::Cmyk(output) => plates.composite_to(shown, output),
            Self::Press(ramps) => press_numbers(plates, ramps),
        };
        if samples.is_empty() { Err("not enough memory to mix the plates".into()) } else { Ok(samples) }
    }
}

/// `spot` alone at each tint, as `press` prints it.
fn ramp(spot: &Spot, press: &Output) -> Vec<[u8; 4]> {
    let mut inks = InkSet::new();
    inks.add(Ink::Spot(spot.clone()));
    let mut planes = vec![vec![0; 256]; 4];
    planes.push((0..=255).collect());
    let conversion = craft_prepress::Conversion::DeviceFormulas;
    let tints = Plates { inks, unseparated: Vec::new(), width: 256, height: 1, dpi: 72.0, conversion, planes };
    tints.composite_to(&[], press).as_chunks::<4>().0.to_vec()
}

/// The process plates' own numbers, with the spot plates printed over them: inks add, as
/// [`Plates::composite_to`] adds them.
fn press_numbers(plates: &Plates, ramps: &[(InkId, Vec<[u8; 4]>)]) -> Vec<u8> {
    let [Some(c), Some(m), Some(y), Some(k)] = craft_prepress::Process::ALL.map(|p| plates.plane(InkId::process(p))) else { return Vec::new() };
    let mut out: Vec<[u8; 4]> = c.iter().zip(m).zip(y).zip(k).map(|(((c, m), y), k)| [*c, *m, *y, *k]).collect();
    for (id, ramp) in ramps {
        let Some(plane) = plates.plane(*id) else { continue };
        for (pixel, tint) in out.iter_mut().zip(plane).filter(|(_, tint)| **tint > 0) {
            let Some(ink) = ramp.get(usize::from(*tint)) else { continue };
            for (under, over) in pixel.iter_mut().zip(ink) {
                *under = 255 - ((u16::from(255 - *under) * u16::from(255 - over) + 127) / 255) as u8;
            }
        }
    }
    out.into_flattened()
}
