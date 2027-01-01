//! Separations Preview: the plates the print PDF puts on film, read back from that PDF.
//!
//! A spread is exported as Export PDF writes it (one PDF page for the spread, with the
//! document bleed) into memory, and `craft_prepress::plates` separates that page: one 8-bit
//! plane per ink, the four process inks and every spot ink the page paints, after the Ink
//! Manager's aliases and spots to process. The preview shows those plates, so it shows what
//! the PDF prints, not what the document model intends.

use std::sync::Arc;

use craft_prepress::{Above, CmsConversion, Fallback, InkId, Options, Plates, Process};
use designcraft_compose::Cache;
use designcraft_doc::{Document, FlattenerSettings, PageSide};
use designcraft_geom::Rect;
use designcraft_pdf::PdfOptions;
pub use designcraft_pdf::Standard;

use crate::{EngineError, Result};

/// The highest resolution a preview separates at, in pixels per inch. craft-prepress further
/// lowers it to fit 4 megapixels per plate.
pub const MAX_DPI: f32 = 300.0;
/// The lowest resolution a preview separates at.
pub const MIN_DPI: f32 = 9.0;
/// The Black percentages rich black can be marked from.
pub const RICH_BLACK_START: std::ops::RangeInclusive<f64> = 50.0..=100.0;
/// The percentage points over the ink limit from which an area is far over: it shows in the darkest red.
pub const SEVERE_EXCESS: f32 = 50.0;
/// The colors of an area just over the ink limit and of one far over it, sRGB.
const OVER_LIMIT: ([u8; 3], [u8; 3]) = ([255, 170, 170], [130, 0, 0]);
/// The color rich black areas show in, sRGB: apart from the ink limit's reds in hue and lightness.
const RICH_BLACK: [u8; 3] = [0, 110, 230];

/// What a view marks over its picture. Every ink counts, shown or not, as the press lays them all down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Overlay {
    #[default]
    None,
    /// Areas whose total ink is over this percentage.
    InkLimit(f32),
    /// Areas with Black from this percentage and any Cyan, Magenta or Yellow under it.
    RichBlack(f32),
}

impl Overlay {
    /// The marked pixels of `plates`; `None` with nothing to mark, or for a percentage that isn't finite.
    pub fn marked(self, plates: &Plates) -> Option<Above> {
        match self {
            Overlay::InkLimit(limit) if limit.is_finite() => Some(over_limit(plates, limit)),
            Overlay::RichBlack(start) if start.is_finite() => Some(rich_black(plates, start)),
            _ => None,
        }
    }
}

/// An amount of ink as plates hold it, set against percentages as people enter them. A plate rounds
/// a tint to one of 255 steps, so a byte between none and full stands for any tint half a step
/// either way: 95% is held as 242 (94.9%) and 50% as 128 (50.2%). A percentage counts as reached when
/// the inks can have been entered at it, and as passed when they are over it as whole percentages or
/// however they were entered. The preview, `ink.separations` and preflight's ink limit all compare
/// through this.
#[derive(Clone, Copy, Debug, Default)]
struct Amount {
    /// The sum of the inks' bytes.
    bytes: u32,
    /// How many of them were rounded: those neither 0 nor 255.
    rounded: u32,
    /// The sum of the whole percentages nearest to the bytes: what was entered, when that was whole.
    whole: u32,
}

impl Amount {
    fn add(&mut self, tint: u8) {
        self.bytes += u32::from(tint);
        self.rounded += u32::from(tint > 0 && tint < 255);
        self.whole += (u32::from(tint) * 100 + 127) / 255;
    }

    fn percent(self) -> f32 {
        (f64::from(self.bytes) * 100.0 / 255.0) as f32
    }

    /// `percent` in half steps of a plate, 510 to 100%. A whole one that falls on a half step is exact.
    fn half_steps(percent: f32) -> f64 {
        f64::from(percent.max(0.0)) * 510.0 / 100.0
    }

    /// Whether the inks are over `percent`: as the plates hold them and as whole percentages, or by more
    /// than the plates' rounding. Whole percentages that add up to it aren't over it.
    fn passes(self, percent: f32) -> bool {
        let limit = Self::half_steps(percent);
        let as_whole = f64::from(2 * self.bytes) > limit && f64::from(self.whole) > f64::from(percent.max(0.0));
        as_whole || f64::from(2 * self.bytes - self.rounded) > limit
    }

    /// Whether the inks can have been entered at `percent` or more.
    fn reaches(self, percent: f32) -> bool {
        f64::from(2 * self.bytes + self.rounded) >= Self::half_steps(percent)
    }

    /// Whether the inks are [`SEVERE_EXCESS`] or more over an ink limit.
    fn is_severe(self, limit: f32) -> bool {
        self.reaches(limit.max(0.0) + SEVERE_EXCESS)
    }

    /// The red of an area over an ink limit: the further over, the darker, darkest when severe.
    fn red(self, limit: f32) -> [u8; 3] {
        let t = if self.is_severe(limit) { 1.0 } else { ((self.percent() - limit.max(0.0)) / SEVERE_EXCESS).clamp(0.0, 1.0) };
        let mix = |light: u8, dark: u8| (f32::from(light) + t * (f32::from(dark) - f32::from(light))).round() as u8;
        let ([r0, g0, b0], [r1, g1, b1]) = OVER_LIMIT;
        [mix(r0, r1), mix(g0, g1), mix(b0, b1)]
    }
}

/// The total ink of every pixel, row by row.
fn totals(plates: &Plates) -> Vec<Amount> {
    let mut totals = vec![Amount::default(); plates.planes.first().map_or(0, Vec::len)];
    for plane in &plates.planes {
        totals.iter_mut().zip(plane).for_each(|(total, tint)| total.add(*tint));
    }
    totals
}

fn above(plates: &Plates, mask: Vec<bool>) -> Above {
    let count = mask.iter().filter(|marked| **marked).count();
    Above { width: plates.width, height: plates.height, mask, count }
}

/// The pixels of `plates` whose total ink is over `limit` percent. Inks entered at percentages that
/// add up to the limit aren't over it.
pub fn over_limit(plates: &Plates, limit: f32) -> Above {
    above(plates, totals(plates).into_iter().map(|total| total.passes(limit)).collect())
}

/// The pixels of `plates` with Black entered at `start` percent or more and any Cyan, Magenta or
/// Yellow under it. Spot inks never make a black rich.
fn rich_black(plates: &Plates, start: f32) -> Above {
    let plane = |ink: Process| plates.plane(InkId::process(ink)).unwrap_or_default();
    let under = [Process::Cyan, Process::Magenta, Process::Yellow].map(plane);
    let rich = |(at, black): (usize, &u8)| {
        let mut amount = Amount::default();
        amount.add(*black);
        *black > 0 && amount.reaches(start) && under.iter().any(|plane| plane.get(at).is_some_and(|tint| *tint > 0))
    };
    above(plates, plane(Process::Black).iter().enumerate().map(rich).collect())
}

/// The pixels of `plates` at least [`SEVERE_EXCESS`] over an ink limit of `limit` percent.
pub fn severe_pixels(plates: &Plates, limit: f32) -> usize {
    totals(plates).into_iter().filter(|total| total.is_severe(limit)).count()
}

/// A spread separated into plates.
pub struct Sheet {
    pub spread: usize,
    /// The PDF page's area in spread coordinates: the spread's trim plus the document bleed.
    pub area: Rect,
    pub plates: Plates,
    /// The printing condition the composite converts process plates through.
    cms: CmsConversion,
    /// Export warnings, and one when the resolution was lowered to fit the plate size.
    pub warnings: Vec<String>,
}

impl std::fmt::Debug for Sheet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sheet").field("spread", &self.spread).field("area", &self.area).field("plates", &self.plates).finish_non_exhaustive()
    }
}

/// The area spread `si`'s print PDF page covers, in spread coordinates (the trim and the bleed,
/// as the PDF writer lays out a spread sheet).
fn sheet_area(doc: &Document, si: usize) -> Option<Rect> {
    let sp = doc.spreads.get(si)?;
    let b = doc.settings.bleed.map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 });
    // Bleed is top, bottom, inside, outside; single-sided pages read inside as left.
    let lr = |side: PageSide| if side == PageSide::Left { (b[3], b[2]) } else { (b[2], b[3]) };
    let outer = sp.outer_page_indices();
    let l = outer.and_then(|(l, _)| sp.pages.get(l)).map_or(b[2], |p| lr(p.side).0);
    let r = outer.and_then(|(_, r)| sp.pages.get(r)).map_or(b[3], |p| lr(p.side).1);
    let trim = sp.bounds();
    Some(Rect::new(trim.x0 - l, trim.y0 - b[0], trim.x1 + r, trim.y1 + b[1]))
}

/// The print profile: the CMYK space's output intent in `cms`, as PDF/X-4 export embeds it.
pub(crate) fn printing_condition(cms: &designcraft_color::cms::Cms) -> (Fallback, CmsConversion) {
    let Ok(intent) = cms.output_intent() else { return (Fallback::Fogra39, CmsConversion::fogra39()) };
    match CmsConversion::new(&intent.icc) {
        Ok(cms) => (Fallback::Profile(Arc::from(intent.icc.as_ref())), cms),
        Err(_) => (Fallback::Fogra39, CmsConversion::fogra39()),
    }
}

/// The warning that a `sheet` was separated at `used` dpi because `dpi`, which `wanted` puts into
/// words, would pass `max_pixels` per plate or the renderer's side limit, which holds `along`.
/// `None` unless `used` is more than a tenth lower, so that the two differ at one decimal place.
pub(crate) fn lowered(used: f32, dpi: f32, wanted: &str, sheet: &str, max_pixels: f32, along: &str) -> Option<String> {
    (used < dpi - 0.1).then(|| {
        format!(
            "separated at {used:.1} dpi, not {wanted}: at that resolution the {sheet} would be more than {:.0} megapixels per plate or 8192 pixels {along}",
            max_pixels / 1.0e6
        )
    })
}

/// The Export PDF settings that change what a page prints.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Print {
    pub standard: Standard,
    pub compress_images: bool,
    /// What the transparency flattener runs with; `None` keeps transparency live.
    pub flatten: Option<FlattenerSettings>,
}

/// Exports spread `si` as Export PDF prints it with `print` (one page for the spread, with
/// the document bleed, without printer's marks, with form fields as a print shows them) and separates it at `dpi`, clamped to
/// [`MIN_DPI`]–[`MAX_DPI`]. A spread larger than [`craft_prepress::MAX_PLATE_PIXELS`] at that
/// resolution is separated at a lower one; `plates.dpi` says which, and a warning says it was
/// lowered (#2945). A request outside that range is clamped, and a warning says that too.
pub fn separate(doc: &Document, cache: &Cache, si: usize, dpi: f32, print: &Print) -> Result<Sheet> {
    let sp = doc.spreads.get(si).ok_or_else(|| EngineError::Other(format!("spread {si} does not exist")))?;
    let first = doc.first_page_of_spread(si);
    let pages: Vec<usize> = (first..first.saturating_add(sp.pages.len())).collect();
    let area = sheet_area(doc, si).ok_or_else(|| EngineError::Other(format!("spread {si} does not exist")))?;
    let opts = PdfOptions {
        pages: Some(pages),
        spreads: true,
        bleed: true,
        standard: print.standard,
        compress_images: print.compress_images,
        ..PdfOptions::default()
    };
    let printed = designcraft_pdf::with_printed_fields(doc);
    let doc = printed.as_ref().unwrap_or(doc);
    let report = crate::cmd::print_pdf(doc, cache, &opts, print.flatten.as_ref())?;
    let asked = dpi;
    let dpi = if dpi.is_finite() { dpi.clamp(MIN_DPI, MAX_DPI) } else { MIN_DPI };
    let (fallback, cms) = printing_condition(&designcraft_color::cms::active());
    let plates = craft_prepress::plates(&report.bytes, 0, dpi, &Options { overprint: true, fallback })
        .map_err(|e| EngineError::Other(format!("separations: {e}")))?;
    let mut warnings = report.warnings;
    // Total-ink checks depend on resolution (a thin rich-black rule averages under the limit at a
    // low one), so a resolution lowered to fit the plate size is said, not only reported.
    // A request outside the range was clamped first; that one is said too.
    let wanted = if asked == dpi { format!("the {dpi:.1} dpi asked for") } else { format!("{dpi:.1} dpi ({asked} dpi was asked for)") };
    if let Some(warning) = lowered(plates.dpi, dpi, &wanted, "spread", craft_prepress::MAX_PLATE_PIXELS, "a side") {
        warnings.push(warning);
    } else if asked != dpi {
        // Clamped to the supported range and kept there: the plate size isn't the reason.
        let bound = if dpi >= MAX_DPI { "the most" } else { "the least" };
        warnings.push(format!("separated at {dpi:.1} dpi, {bound} supported: {asked} dpi was asked for"));
    }
    Ok(Sheet { spread: si, area, plates, cms, warnings })
}

/// The process ink a plate name denotes in any case, after [`craft_prepress::normalize_name`].
fn process_in_any_case(name: &str) -> Option<Process> {
    let name = craft_prepress::normalize_name(name);
    Process::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(&name))
}

impl Sheet {
    /// The ink a plate name denotes: the plate of that exact name (after
    /// [`craft_prepress::normalize_name`]: process `Cyan`, or a spot named `cyan`), else a process
    /// ink by its name in any case (`cyan` when no spot has that name).
    pub fn ink(&self, name: &str) -> Option<InkId> {
        self.plates.inks.lookup(name).or_else(|| process_in_any_case(name).map(InkId::process))
    }

    /// The ink a stored plate name names: the plate of that exact name (after
    /// [`craft_prepress::normalize_name`]), with no any-case process fallback, so a hidden spot
    /// `cyan` names nothing on a spread without it rather than process Cyan.
    pub fn named(&self, name: &str) -> Option<InkId> {
        self.plates.inks.lookup(name)
    }

    /// Every plate: name and whether it's a spot ink, process inks first.
    pub fn inks(&self) -> Vec<(String, bool)> {
        self.plates.inks.iter().map(|(_, ink)| (ink.name().to_string(), ink.is_spot())).collect()
    }

    /// Which plates a view shows, indexed by [`InkId::index`] with one entry per ink of the sheet:
    /// with `plate`, that ink alone; otherwise every ink not in `hidden`. `plate` and `hidden` hold
    /// stored names, read as [`Sheet::named`] reads them, so a picked spot `cyan` never shows
    /// process Cyan on a spread without that spot. A hidden name the sheet doesn't print is
    /// ignored; a `plate` the sheet doesn't print shows every ink, as the composite, whatever
    /// `hidden` holds.
    pub fn shown(&self, plate: Option<&str>, hidden: &[String]) -> Vec<bool> {
        let n = self.plates.inks.len();
        if let Some(plate) = plate {
            return match self.named(plate) {
                Some(id) => (0..n).map(|i| i == id.index()).collect(),
                None => vec![true; n],
            };
        }
        let mut shown = vec![true; n];
        for id in hidden.iter().filter_map(|name| self.named(name)) {
            if let Some(s) = shown.get_mut(id.index()) {
                *s = false;
            }
        }
        shown
    }

    /// The preview as opaque RGBA8 (`plates.width` × `plates.height`) of the inks `shown`
    /// marks (as [`Sheet::shown`] gives it; inks past its end are shown, so `&[]` shows every
    /// ink): every ink as the composite, several in their own colours, none as paper white, and
    /// one alone as gray film (black is 100%) with `single_black`, else in its own colour. With an
    /// `overlay` that image turns gray and the marked areas show in colour: over the ink limit in
    /// red, darker the further over, and rich black in blue.
    pub fn image(&self, shown: &[bool], overlay: Overlay, single_black: bool) -> Vec<u8> {
        let p = &self.plates;
        let on: Vec<InkId> = p.inks.iter().map(|(id, _)| id).filter(|id| shown.get(id.index()).copied().unwrap_or(true)).collect();
        let film = match on[..] {
            [id] if single_black => p.plane(id),
            _ => None,
        };
        let mut rgb = if on.len() == p.inks.len() {
            p.composite(&[], &self.cms)
        } else if on.is_empty() {
            let len = (p.width as usize).checked_mul(p.height as usize).and_then(|n| n.checked_mul(3)).unwrap_or(0);
            vec![255; len]
        } else if let Some(plane) = film {
            plane.iter().flat_map(|t| [255 - t; 3]).collect()
        } else {
            p.composite(shown, &self.cms)
        };
        if let Some(marked) = overlay.marked(p) {
            for px in rgb.as_chunks_mut::<3>().0 {
                let [r, g, b] = px.map(u32::from);
                let y = ((r * 77 + g * 150 + b * 29) >> 8) as u8;
                *px = [y; 3];
            }
            if let Overlay::InkLimit(limit) = overlay {
                let over = marked.mask.iter().zip(totals(p));
                for (px, (_, total)) in rgb.as_chunks_mut::<3>().0.iter_mut().zip(over).filter(|(_, (over, _))| **over) {
                    *px = total.red(limit);
                }
            } else {
                marked.paint(&mut rgb, RICH_BLACK);
            }
        }
        rgb.as_chunks::<3>().0.iter().flat_map(|[r, g, b]| [*r, *g, *b, 255]).collect()
    }

    /// Converts a pixel position to spread coordinates.
    pub fn to_spread(&self, x: u32, y: u32) -> designcraft_geom::Point {
        let k = 72.0 / f64::from(self.plates.dpi.max(f32::MIN_POSITIVE));
        designcraft_geom::Point::new(self.area.x0 + f64::from(x) * k, self.area.y0 + f64::from(y) * k)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::Session;

    /// A letter page with a Gold spot square at (72, 72), a cyan square at (300, 72) and a
    /// 400% square at (72, 400), each 100 pt.
    fn document() -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("swatch.create", &json!({"name": "Gold", "spot": true, "color": {"c": 0, "m": 20, "y": 80, "k": 10}})).unwrap();
        s.execute("swatch.create", &json!({"name": "Rich", "color": {"c": 100, "m": 100, "y": 100, "k": 100}})).unwrap();
        for (rect, swatch) in [([72, 72, 172, 172], "Gold"), ([300, 72, 400, 172], "C=100 M=0 Y=0 K=0"), ([72, 400, 172, 500], "Rich")] {
            let id = s.execute("frame.create", &json!({"rect": rect})).unwrap()["id"].clone();
            s.execute("object.fill", &json!({"swatch": swatch, "ids": [id]})).unwrap();
        }
        s
    }

    fn sheet(s: &Session) -> Sheet {
        separate(&s.doc().unwrap().doc, &s.cache, 0, 36.0, &Print::default()).unwrap()
    }

    /// The tint of `ink` at spread point (`x`, `y`).
    fn tint(sheet: &Sheet, ink: &str, x: f64, y: f64) -> u8 {
        let k = f64::from(sheet.plates.dpi) / 72.0;
        let (px, py) = (((x - sheet.area.x0) * k) as u32, ((y - sheet.area.y0) * k) as u32);
        sheet.plates.tint(sheet.ink(ink).unwrap(), px, py).unwrap()
    }

    #[test]
    fn the_plates_are_the_process_inks_and_the_spot_and_the_spot_plate_shows_only_the_spot() {
        let s = document();
        let sheet = sheet(&s);
        let names: Vec<(String, bool)> = sheet.inks();
        let expected: Vec<(String, bool)> =
            [("Cyan", false), ("Magenta", false), ("Yellow", false), ("Black", false), ("Gold", true)].map(|(n, sp)| (n.to_string(), sp)).into();
        assert_eq!(names, expected);
        assert!(tint(&sheet, "Gold", 122.0, 122.0) > 250, "Gold under the Gold square");
        assert_eq!(tint(&sheet, "Gold", 350.0, 122.0), 0, "no Gold under the cyan square");
        assert_eq!(tint(&sheet, "Gold", 122.0, 450.0), 0, "no Gold under the 400% square");
        assert_eq!(tint(&sheet, "cyan", 122.0, 122.0), 0, "the spot isn't separated into process");
        assert!(tint(&sheet, "cyan", 350.0, 122.0) > 250);

        // The Gold plate alone: film only where the Gold square is.
        let img = sheet.image(&sheet.shown(Some("Gold"), &[]), Overlay::None, true);
        let at = |x: f64, y: f64| {
            let k = f64::from(sheet.plates.dpi) / 72.0;
            let i = (((y - sheet.area.y0) * k) as usize * sheet.plates.width as usize + ((x - sheet.area.x0) * k) as usize) * 4;
            [img[i], img[i + 1], img[i + 2]]
        };
        assert!(at(122.0, 122.0).iter().all(|v| *v < 5), "{:?}", at(122.0, 122.0));
        assert_eq!(at(350.0, 122.0), [255; 3]);
        assert_eq!(at(122.0, 450.0), [255; 3]);
        let inked = img.as_chunks::<4>().0.iter().filter(|px| px[0] < 128).count();
        let square = (100.0 * f64::from(sheet.plates.dpi) / 72.0).powi(2);
        assert!((inked as f64 - square).abs() < square * 0.1, "{inked} dark pixels, the square has {square}");
    }

    /// #2945: a page too large for 4 megapixels a plate at the dpi asked for is separated at a
    /// lower one, and the result says so; one that fits says nothing.
    #[test]
    fn a_lowered_resolution_is_a_warning() {
        let run = |preset: &str, dpi: u32| {
            let mut s = Session::new();
            s.execute("file.new", &json!({"preset": preset, "facingPages": false, "pages": 1})).unwrap();
            s.execute("ink.separations", &json!({"dpi": dpi})).unwrap()
        };
        let lowered = |r: &serde_json::Value| {
            r["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().is_some_and(|w| w.contains("dpi asked for"))).count()
        };
        let a3 = run("A3", 300);
        let used = a3["dpi"].as_f64().unwrap();
        assert!(used < 150.0, "{a3}");
        assert_eq!(lowered(&a3), 1, "{a3}");
        let text =
            a3["warnings"].as_array().and_then(|ws| ws.iter().filter_map(|w| w.as_str()).find(|w| w.contains("dpi asked for"))).unwrap_or_default();
        assert!(text.contains(&format!("separated at {used:.1} dpi, not the 300.0 dpi asked for")), "{text}");
        let a5 = run("A5", 72);
        assert_eq!(a5["dpi"].as_f64(), Some(72.0));
        assert_eq!(lowered(&a5), 0, "{a5}");
        // A caller of `separate` asking for more than MAX_DPI is told what it asked for, and what
        // that was clamped to.
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A3", "facingPages": false, "pages": 1})).unwrap();
        let sheet = separate(&s.doc().unwrap().doc, &s.cache, 0, 600.0, &Print::default()).unwrap();
        let text = sheet.warnings.iter().find(|w| w.contains("dpi was asked for")).cloned().unwrap_or_default();
        assert!(
            text.starts_with(&format!("separated at {:.1} dpi, not 300.0 dpi (600 dpi was asked for)", sheet.plates.dpi)),
            "{:?}",
            sheet.warnings
        );
        // A request outside the range that the plates then keep is said too, without the plate size.
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A6", "facingPages": false, "pages": 1})).unwrap();
        for (asked, said) in [
            (600.0, "separated at 300.0 dpi, the most supported: 600 dpi was asked for"),
            (4.0, "separated at 9.0 dpi, the least supported: 4 dpi was asked for"),
        ] {
            let sheet = separate(&s.doc().unwrap().doc, &s.cache, 0, asked, &Print::default()).unwrap();
            let clamped: Vec<_> = sheet.warnings.iter().filter(|w| w.contains("was asked for")).collect();
            assert_eq!(clamped, [said], "{asked}: {:?}", sheet.warnings);
        }
        let sheet = separate(&s.doc().unwrap().doc, &s.cache, 0, 300.0, &Print::default()).unwrap();
        assert!(!sheet.warnings.iter().any(|w| w.contains("dpi")), "a request in range that fits says nothing: {:?}", sheet.warnings);
    }

    #[test]
    fn ink_limit_flags_the_400_percent_area() {
        let mut s = document();
        let r = s.execute("ink.separations", &json!({"dpi": 36, "inkLimit": 300})).unwrap();
        assert!(r["maxTotal"].as_f64().unwrap() > 399.0, "{r}");
        let regions = r["overLimit"]["regions"].as_array().unwrap();
        assert_eq!(regions.len(), 1, "{r}");
        let (x, y) = (regions[0]["x"].as_f64().unwrap(), regions[0]["y"].as_f64().unwrap());
        assert!((x - 72.0).abs() < 3.0 && (y - 400.0).abs() < 3.0, "the 400% square: {r}");
        assert!(r["inks"].as_array().unwrap().iter().any(|i| i["name"] == "Gold" && i["spot"] == true));

        let sheet = sheet(&s);
        let img = sheet.image(&[], Overlay::InkLimit(300.0), true);
        let k = f64::from(sheet.plates.dpi) / 72.0;
        let at = |x: f64, y: f64| {
            let i = (((y - sheet.area.y0) * k) as usize * sheet.plates.width as usize + ((x - sheet.area.x0) * k) as usize) * 4;
            [img[i], img[i + 1], img[i + 2]]
        };
        let over = at(122.0, 450.0);
        assert!(over[0] > over[1] + 50 && over[1] == over[2], "the 400% square is red: {over:?}");
        let gray = at(350.0, 122.0);
        assert!(gray[0] == gray[1] && gray[1] == gray[2], "under the limit the preview is gray: {gray:?}");
    }

    /// PRE-008: two plates of five shown are a composite of those two inks in their colours,
    /// unlike one plate alone (gray film) or every ink.
    #[test]
    fn two_shown_plates_composite_in_their_own_colours() {
        let mut s = document();
        // A Gold square overprinting the cyan square, so Cyan and Gold both print there.
        let id = s.execute("frame.create", &json!({"rect": [300, 72, 400, 172]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"swatch": "Gold", "ids": [id]})).unwrap();
        s.execute("object.attributes", &json!({"overprintFill": true, "ids": [id]})).unwrap();
        let sheet = sheet(&s);
        let two = sheet.shown(None, &["Cyan".to_string(), "Magenta".to_string(), "Yellow".to_string()]);
        assert_eq!(two.iter().filter(|s| **s).count(), 2, "Black and Gold: {two:?}");
        let k = f64::from(sheet.plates.dpi) / 72.0;
        let at = |img: &[u8]| {
            let i = (((122.0 - sheet.area.y0) * k) as usize * sheet.plates.width as usize + ((350.0 - sheet.area.x0) * k) as usize) * 4;
            [img[i], img[i + 1], img[i + 2]]
        };
        let shown = at(&sheet.image(&two, Overlay::None, true));
        let alone = at(&sheet.image(&sheet.shown(Some("Gold"), &[]), Overlay::None, true));
        let all = at(&sheet.image(&[], Overlay::None, true));
        let apart = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).any(|(x, y)| x.abs_diff(y) > 20);
        assert!(apart(shown, alone) && apart(shown, all), "two shown {shown:?}, Gold alone {alone:?}, every ink {all:?}");
        assert!(shown[0].abs_diff(shown[2]) > 20, "Gold shows in its colour, not gray: {shown:?}");
    }

    #[test]
    fn a_plate_the_sheet_does_not_print_shows_every_ink_whatever_is_hidden() {
        let sheet = sheet(&document());
        let hidden = ["Cyan".to_string()];
        assert!(sheet.shown(Some("Silver"), &hidden).iter().all(|s| *s), "{:?}", sheet.shown(Some("Silver"), &hidden));
        assert!(!sheet.shown(None, &hidden).iter().all(|s| *s), "without a plate, hidden applies");
    }

    #[test]
    fn a_spot_aliased_to_another_spot_prints_on_its_plate() {
        let mut s = document();
        s.execute("swatch.create", &json!({"name": "Silver", "spot": true, "color": {"c": 0, "m": 0, "y": 0, "k": 40}})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [300, 400, 400, 500]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"swatch": "Silver", "ids": [id]})).unwrap();
        assert!(sheet(&s).ink("Silver").is_some());
        s.execute("ink.options", &json!({"ink": "Gold", "alias": "Silver"})).unwrap();
        let sheet = sheet(&s);
        assert!(sheet.ink("Gold").is_none(), "{:?}", sheet.inks());
        assert!(tint(&sheet, "Silver", 122.0, 122.0) > 250, "Gold's square is on the Silver plate");
        assert!(tint(&sheet, "Silver", 350.0, 450.0) > 250);
    }

    #[test]
    fn a_saved_document_with_ink_settings_loads_and_its_preview_applies_them() {
        let s = document();
        let mut v = serde_json::to_value(&*s.doc().unwrap().doc).unwrap();
        // Ink Manager settings as documents save them.
        v["inks"] = json!({"allToProcess": false, "toProcess": ["Gold"], "aliases": []});
        let doc: Document = serde_json::from_value(v).unwrap();
        assert_eq!(doc.inks.to_process, ["Gold"]);
        let sheet = separate(&doc, &s.cache, 0, 36.0, &Print::default()).unwrap();
        assert!(sheet.ink("Gold").is_none(), "Gold prints as process: {:?}", sheet.inks());
        assert!(tint(&sheet, "Yellow", 122.0, 122.0) > 150, "Gold's yellow");
    }

    /// Pseudorandom numbers below `n`, the same every run.
    struct Dice(u64);
    impl Dice {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    /// Plates of the process inks and a spot for each further plane.
    fn plates_of(width: usize, height: usize, planes: Vec<Vec<u8>>) -> Plates {
        use craft_prepress::{Alternate, Conversion, Ink, InkSet, Spot};
        let mut inks = InkSet::new();
        for i in 4..planes.len() {
            inks.add(Ink::Spot(Spot { name: format!("Spot {i}"), alternate: Alternate::Cmyk([0.0, 0.2, 0.8, 0.1]), solidity: None }));
        }
        let (width, height) = (width as u32, height as u32);
        Plates { inks, unseparated: Vec::new(), width, height, dpi: 72.0, conversion: Conversion::DeviceFormulas, planes }
    }

    /// A small sheet of the process inks and up to three spots, its tints mostly at the edges the
    /// marks turn on; `coarse` keeps to multiples of 20%, so totals land exactly on a limit.
    fn generated(dice: &mut Dice, coarse: bool) -> Sheet {
        let (width, height, spots) = (1 + dice.below(9), 1 + dice.below(7), dice.below(4));
        let tints: &[u8] = if coarse { &[0, 0, 51, 102, 204, 255, 255] } else { &[0, 0, 0, 1, 7, 90, 127, 128, 242, 243, 254, 255, 255] };
        let planes = (0..4 + spots).map(|_| (0..width * height).map(|_| tints[dice.below(tints.len())]).collect()).collect();
        let plates = plates_of(width, height, planes);
        Sheet { spread: 0, area: Rect::new(0.0, 0.0, 1.0, 1.0), plates, cms: CmsConversion::fogra39(), warnings: Vec::new() }
    }

    /// Which of `n` inks a view shows: any set, every ink, or one alone.
    fn some_shown(dice: &mut Dice, n: usize) -> Vec<bool> {
        let (kind, only) = (dice.below(3), dice.below(n));
        (0..n).map(|i| if kind == 0 { dice.below(2) == 0 } else { kind == 1 || i == only }).collect()
    }

    /// A pixel over the ink limit by `excess`, in 1/255 of a percentage point: from light to dark red over 50 points.
    fn is_red(px: [u8; 3], excess: i64) -> bool {
        let t = (excess as f64 / (255.0 * 50.0)).min(1.0);
        let want = [255.0 - t * 125.0, 170.0 - t * 170.0, 170.0 - t * 170.0];
        px.into_iter().zip(want).all(|(got, want)| (f64::from(got) - want).abs() <= 1.0)
    }

    /// The ink limit's reds, the rich black marks and the single-plate pictures against per-pixel
    /// integer arithmetic on generated plates: totals at, just over and far over the limit, Black at
    /// the start, traces of colour under it, hidden plates and one plate alone. Half a step of each
    /// ink neither empty nor full is the plates' rounding, which marks a total only when its whole
    /// percentages are over the limit too.
    #[test]
    fn marks_and_single_plates_match_a_per_pixel_model() {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        // How often each case came up: over the limit, far over, its bytes exactly at it, rich black, one plate alone.
        let mut seen = [0_usize; 5];
        for round in 0..400 {
            let sheet = generated(&mut dice, round % 2 == 0);
            let planes = &sheet.plates.planes;
            let shown = some_shown(&mut dice, planes.len());
            let single_black = dice.below(2) == 0;
            // Whole percentages, so the model compares integers: a tint byte is 100/255 percent.
            let (limit, start) = (20 * dice.below(26), 50 + dice.below(51));
            let picture = |overlay| -> Vec<[u8; 3]> {
                sheet.image(&shown, overlay, single_black).as_chunks::<4>().0.iter().map(|[r, g, b, _]| [*r, *g, *b]).collect()
            };
            let (base, red, blue) = (picture(Overlay::None), picture(Overlay::InkLimit(limit as f32)), picture(Overlay::RichBlack(start as f32)));
            let on: Vec<usize> = (0..planes.len()).filter(|i| shown[*i]).collect();
            let colours = sheet.plates.composite(&shown, &sheet.cms);
            seen[4] += usize::from(on.len() == 1);
            let mut severe = 0;
            for (at, colour) in colours.as_chunks::<3>().0.iter().enumerate() {
                let expected = match on[..] {
                    [] => [255; 3],
                    [only] if single_black => [255 - planes[only][at]; 3],
                    _ => *colour,
                };
                let [r, g, b] = expected.map(u32::from);
                let gray = [((77 * r + 150 * g + 29 * b) / 256) as u8; 3];
                let bytes = planes.iter().map(|p| i64::from(p[at])).sum::<i64>();
                let rounded = planes.iter().filter(|p| (1..255).contains(&p[at])).count() as i64;
                let limit = limit as i64;
                let excess = 100 * bytes - 255 * limit;
                let whole = planes.iter().map(|p| (i64::from(p[at]) * 100 + 127) / 255).sum::<i64>();
                let over = 100 * (2 * bytes - rounded) > 510 * limit || (excess > 0 && whole > limit);
                let far = 100 * (2 * bytes + rounded) >= 510 * (limit + 50);
                let black = usize::from(planes[3][at]);
                let steps = 2 * black + usize::from((1..255).contains(&black));
                let rich = 100 * steps >= 510 * start && planes[..3].iter().any(|p| p[at] > 0);
                let right = [
                    base[at] == expected,
                    if over { is_red(red[at], if far { 255 * 50 } else { excess }) } else { red[at] == gray },
                    blue[at] == if rich { RICH_BLACK } else { gray },
                ];
                let what = format!("round {round}, pixel {at}, shown {shown:?}, limit {limit}, start {start}, excess {excess}, rich {rich}");
                assert_eq!(right, [true; 3], "{what}: {:?} {:?} {:?} over {expected:?}", base[at], red[at], blue[at]);
                severe += usize::from(far);
                for (count, case) in seen.iter_mut().zip([over, far, excess == 0 && limit > 0, rich]) {
                    *count += usize::from(case);
                }
            }
            assert_eq!(severe_pixels(&sheet.plates, limit as f32), severe, "round {round}, limit {limit}");
        }
        assert!(seen.iter().all(|n| *n > 20), "every case came up: {seen:?}");
    }

    /// Inks entered in whole percentages, held as the plates round them, against exact arithmetic on
    /// what was entered: a total at the limit is not over it, Black at the start is rich, and an ink
    /// further off than the plates' rounding (one step per rounded ink) is marked as entered.
    #[test]
    fn marks_agree_with_the_percentages_entered() {
        let mut dice = Dice(0x2545_f491_4f6c_dd1d);
        // How often each case came up: a total at the limit, over it, far over it, Black at the start.
        let mut seen = [0_usize; 4];
        for round in 0..4000 {
            let usual = [0, 0, 5, 25, 30, 50, 50, 70, 75, 95, 100, 100];
            let inks = 4 + dice.below(4);
            let entered: Vec<usize> = (0..inks).map(|_| if dice.below(3) == 0 { dice.below(101) } else { usual[dice.below(usual.len())] }).collect();
            let total: usize = entered.iter().sum();
            let limit = match dice.below(3) {
                0 => total,
                1 => (total + dice.below(9)).saturating_sub(4),
                _ => 20 * dice.below(26),
            };
            let start = if dice.below(2) == 0 { entered[3].clamp(50, 100) } else { 50 + dice.below(51) };
            let bytes: Vec<u8> = entered.iter().map(|percent| ((percent * 255 + 50) / 100) as u8).collect();
            let rounded = bytes.iter().filter(|b| (1..255).contains(*b)).count();
            let step = 100 * bytes.iter().filter(|b| (1..255).contains(*b)).count();
            let plates = plates_of(1, 1, bytes.iter().map(|b| vec![*b]).collect());
            let marks = |overlay: Overlay| overlay.marked(&plates).unwrap().count == 1;
            let (over, severe) = (marks(Overlay::InkLimit(limit as f32)), severe_pixels(&plates, limit as f32) == 1);
            let what = format!("round {round}: {entered:?} is {total}%, limit {limit}, start {start}: over {over}, severe {severe}");
            assert!(total > limit || !over, "{what}");
            // One point is 2.55 steps: with six inks or more, rounding can hide it.
            assert!(over || total <= limit || (rounded > 5 && (total - limit) * 510 <= step), "{what}");
            assert!(severe || total < limit + 50, "{what}");
            assert!(!severe || total >= limit + 50 || (limit + 50 - total) * 255 <= step, "{what}");
            let rich = entered[3] >= start && entered[..3].iter().any(|ink| *ink > 0);
            assert_eq!(marks(Overlay::RichBlack(start as f32)), rich, "{what}");
            for (count, case) in seen.iter_mut().zip([total == limit && limit > 0, over, severe, entered[3] == start && rich]) {
                *count += usize::from(case);
            }
        }
        assert!(seen.iter().all(|n| *n > 100), "every case came up: {seen:?}");
    }

    /// PRE-016: what doesn't print is on no plate: an object on a layer that doesn't print, and a nonprinting one.
    #[test]
    fn what_does_not_print_is_on_no_plate() {
        let mut s = document();
        assert!(tint(&sheet(&s), "Cyan", 350.0, 122.0) > 250);
        let layer = s.execute("layer.new", &json!({"name": "Notes"})).unwrap()["id"].clone();
        s.execute("layer.activate", &json!({"id": layer})).unwrap();
        for rect in [[72, 550, 172, 650], [300, 550, 400, 650]] {
            let id = s.execute("frame.create", &json!({"rect": rect})).unwrap()["id"].clone();
            s.execute("object.fill", &json!({"swatch": "Rich", "ids": [id]})).unwrap();
            if rect[0] == 300 {
                s.execute("object.attributes", &json!({"nonprinting": true, "ids": [id]})).unwrap();
            }
        }
        let black = |s: &Session| [122.0, 350.0].map(|x| tint(&sheet(s), "Black", x, 600.0) > 250);
        assert_eq!(black(&s), [true, false], "the nonprinting object is left out");
        s.execute("layer.set", &json!({"id": layer, "printable": false})).unwrap();
        assert_eq!(black(&s), [false, false], "and the layer that doesn't print");
    }
}
