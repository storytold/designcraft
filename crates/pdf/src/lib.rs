//! DesignCraft PDF export (print), written with `krilla`.
//!
//! [`export_pdf`] writes one PDF page per document page (or per spread) and mirrors the renderer's
//! walk (`designcraft-render`): layers back to front, parent items first (with page-number markers
//! resolved for each page), then the spread's own items. What goes into the file:
//!
//! - **Boxes:** MediaBox = trim + bleed (+ the slug area, + room for printer's marks), TrimBox = the
//!   page, BleedBox = page + bleed (the document's or the export's own). Content is clipped to the
//!   bleed box, and to the slug area too when it is included.
//! - **Vectors:** fills (solid and gradient swatches), strokes with alignment, dashes, caps, joins
//!   and miter limits, corner options, opacity and blend modes (transparency groups), the simple
//!   drop shadow.
//! - **Colour:** CMYK as DeviceCMYK, RGB as DeviceRGB, Gray as DeviceGray, spot swatches (and their
//!   tints) as `/Separation` with the swatch's own values as the alternate space, `[Registration]`
//!   as `/Separation /All`.
//!   Gradient stops on swatches shade in their inks: one spot with tints of itself or `[Paper]`
//!   as a `/Separation` shading, a spot with process inks or a second spot as `/DeviceN`
//!   (process colorants first; not in PDF/A, which goes to process color with a warning), and in
//!   print a process gradient to `[Paper]` as DeviceCMYK. Plain-color stops keep their own
//!   space; gradients mixing RGB with CMYK or Gray are converted to RGB with an export warning
//!   (into an sRGB Output destination every stop is RGB, without a warning).
//! - **Overprint:** Overprint Fill, Stroke and Gap, overprinting text and 100% [Black] (when
//!   Appearance of Black says so) as `/op` and `/OP` with `/OPM 1`; left out of PDF/A.
//! - **Images:** clipped to their frame; JPEG data is passed through, PNG/GIF/WebP are embedded
//!   losslessly. Compression ([`PdfOptions::compression`], craft-pdf's settings model)
//!   downsamples colour, greyscale and monochrome images (told from their pixels) above a
//!   resolution (pixel width over the widest placement drawn; bicubic, average or subsample, with
//!   colour weighted by alpha) and writes opaque colour and grey ones
//!   as JPEG at the class's quality when its codec is `jpeg` ([`PdfOptions::compress_images`]:
//!   quality 90 for `auto`); a JPEG is re-encoded only when downsampled or converted (below). CMYK
//!   rasters keep their inks (TIFF, Photoshop, JPEG) and go in as CMYK JPEG when they are opaque
//!   and the colour class's codec is `jpeg`, or `auto` with a JPEG source, else lossless; PDF/A takes them as RGB. PDF/X-4 and PDF/A images are written without interpolation.
//!   In PDF/X-4 an RGB image without a PDF 1.6-compatible profile of its own carries sRGB
//!   (`assets/icc/sRGB-v2-magic.icc`).
//! - **Output colour conversion** ([`PdfOptions::output`]): Convert to Destination turns RGB
//!   colours and rasters into a CMYK destination profile, and working-space CMYK too when the
//!   destination is another profile (by its ICC data, not its name); a CMYK JPEG with a CMYK
//!   profile of its own is converted from that profile unless it is the destination. Preserve
//!   Numbers keeps CMYK numbers. A CMYK destination is the blending space and, in PDF/X only, the output intent. Grey
//!   stays grey; placed PDF and SVG content and images that can't be decoded keep their own
//!   colours, with a warning; PDF/A is left RGB, with a warning for a CMYK destination.
//!   An sRGB destination (with either conversion) writes RGB only, in PDF/A too: CMYK colours and
//!   rasters as RGB, spot colours and `[Registration]` as process colours, blending in RGB and no
//!   CMYK profile, except what placed PDF and SVG content brings; PDF/X leaves it out with a warning.
//! - **Text as real text:** the composed glyph runs are emitted with embedded, subsetted fonts and a
//!   Unicode mapping taken from the story text (ligatures, page numbers and inserted hyphens get the
//!   right characters), so text is selectable and searchable.
//! - **Marks:** crop marks, bleed marks, registration targets and a page-information line, drawn in
//!   `[Registration]`; colour bars in the process inks at their own values, whatever the Output destination.
//! - **Standards:** PDF/A-2b through krilla's validator and PDF/X-4 output intent/identification
//!   with built-in conformance checks. PDF/X-1a:2003 is the PDF/X-4 print file flattened by
//!   craft-prepress (no transparency, only DeviceCMYK, DeviceGray, Separation and DeviceN) and
//!   written by krilla as PDF 1.4 with the PDF/X-1a identification. `designcraft-cli validate-pdf` exposes those checks for CI.
//!
//! Not yet: tagged PDF, bookmarks, hyperlinks, layers as optional content.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod color_out;
mod export;
mod gradient_inks;
pub mod inks;
mod links;
mod marks;
mod text;

mod default_cmyk;
mod forms;
mod optional_content;
mod pdfx;
mod pdfx1a;
mod svg_options;
mod transitions;
pub use export::{
    BookletKind, BookletOptions, GrayPage, booklet_pairs, drawn_children, export_booklet, export_pdf, export_pdf_with_report, gray_pdf,
    item_exported, layer_exported, merge_pdfs, print_color, sheet_spreads, shown_parent_items,
};
pub use pdfx::{check_pdfx4, has_rgb_groups, make_pdfx4, pdfx_version};
pub use pdfx1a::check_pdfx1a;
pub use transitions::{add_blend_space, add_catalog_entries, add_page_entries, add_transitions, first_page_ref};

/// PDF standard to target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Standard {
    /// Plain PDF 1.7.
    #[default]
    None,
    /// PDF/X-4 (PDF 1.6, trim/bleed boxes, output intent and identification).
    PdfX4,
    /// PDF/X-1a:2003 (PDF 1.4, CMYK and spot only, no transparency): the PDF/X-4 file flattened.
    PdfX1a,
    /// PDF/A-2b (archival; validated by krilla).
    PdfA2b,
}

impl Standard {
    /// `none`, `x4` / `pdfx4` / `PDF/X-4`, `x1a` / `pdfx1a` / `PDF/X-1a:2003`, `a2b` / `pdfa2b` /
    /// `PDF/A-2b`.
    pub fn parse(s: &str) -> Option<Self> {
        let k: String = s.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
        match k.as_str() {
            "" | "none" => Some(Self::None),
            "x4" | "pdfx4" | "pdfx42008" | "pdfx42010" => Some(Self::PdfX4),
            "x1a" | "pdfx1a" | "pdfx1a2003" => Some(Self::PdfX1a),
            "a2b" | "pdfa2b" => Some(Self::PdfA2b),
            _ => None,
        }
    }

    /// PDF/X: a CMYK output intent, trim boxes, no interpolation.
    pub fn is_pdfx(self) -> bool {
        matches!(self, Self::PdfX4 | Self::PdfX1a)
    }

    /// The standard's name as a warning says it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::None => "PDF",
            Self::PdfX4 => "PDF/X-4",
            Self::PdfX1a => "PDF/X-1a",
            Self::PdfA2b => "PDF/A-2b",
        }
    }
}

/// Printer's marks (Export PDF › Marks and Bleeds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marks {
    pub crop: bool,
    pub bleed: bool,
    /// Document title, page name, date — in the slug area under the page.
    pub page_info: bool,
    /// Registration targets (a circle and a cross) outside the middle of each trim edge.
    pub registration: bool,
    /// Colour bars above the page: the process inks, their overprints and black tints.
    pub color_bars: bool,
    /// Line weight in points (0.25 default).
    pub weight: f64,
    /// Distance of the marks from the trim edge in points (6 default). Marks never start inside
    /// the bleed.
    pub offset: f64,
}

impl Marks {
    pub const NONE: Marks = Marks { crop: false, bleed: false, page_info: false, registration: false, color_bars: false, weight: 0.25, offset: 6.0 };
    /// Crop marks, bleed marks and page information: what `marks: true` asks for. Registration targets and colour bars are
    /// asked for by name.
    pub const ALL: Marks = Marks { crop: true, bleed: true, page_info: true, ..Self::NONE };
    pub fn any(&self) -> bool {
        self.crop || self.bleed || self.page_info || self.registration || self.color_bars
    }
}

impl Default for Marks {
    fn default() -> Self {
        Self::NONE
    }
}

pub use craft_pdf::settings::{
    ColorConversion, CompressionSettings, DOCUMENT_CMYK, Downsample, ImageCodec, ImageCompression, JpegQuality, MonoCodec, MonoCompression,
    OutputSettings,
};

/// The JPEG quality (1–100) an Image Quality choice is written at.
pub fn jpeg_quality(q: JpegQuality) -> u8 {
    match q {
        JpegQuality::Maximum => 95,
        JpegQuality::High => 80,
        JpegQuality::Medium => 60,
        JpegQuality::Low => 40,
        JpegQuality::Minimum => 20,
    }
}

/// The codecs this writer produces, by class: colour and greyscale images as JPEG or Flate
/// (`auto`, `zip`, `jpeg`), monochrome images as Flate (`zip`). Anything else is refused, naming
/// the setting and the values it takes.
pub fn check_compression(c: &CompressionSettings) -> Result<()> {
    const IMAGE_CODECS: [ImageCodec; 3] = [ImageCodec::Auto, ImageCodec::Zip, ImageCodec::Jpeg];
    for (class, codec) in [("color", c.color.compression), ("gray", c.gray.compression)] {
        if !IMAGE_CODECS.contains(&codec) {
            return Err(PdfError::Unsupported(format!("compression.{class}.compression `{}` can't be written: use auto, zip or jpeg", codec.id())));
        }
    }
    if c.mono.compression != MonoCodec::Zip {
        return Err(PdfError::Unsupported(format!("compression.mono.compression `{}` can't be written: use zip", c.mono.compression.id())));
    }
    Ok(())
}

/// Refuse resolutions outside craft-pdf's range for Compression, naming the setting
/// (`compression.color.ppi must be …`).
pub fn check_compression_values(c: &CompressionSettings) -> Result<()> {
    craft_pdf::settings::PdfSettings { compression: c.clone(), ..Default::default() }.check_values().map_err(|e| PdfError::Unsupported(e.message))
}

/// Refuse Output settings this export doesn't honour, naming the setting: it converts colours
/// (`conversion`, `destination`, a CMYK profile or sRGB) and names a CMYK destination, or the
/// working CMYK, as the PDF/X output intent; it writes no other profiles, output condition or trapping key.
pub fn check_output(o: &OutputSettings) -> Result<()> {
    let refuse = |key: &str, what: &str| Err(PdfError::Unsupported(format!("output.{key} can't be honoured: {what}")));
    if let Some(p) = o.profiles {
        return refuse("profiles", &format!("`{}` (profile inclusion follows the standard; leave it unset)", p.id()));
    }
    for (key, v) in [
        ("outputIntent", &o.output_intent),
        ("outputCondition", &o.output_condition),
        ("outputConditionId", &o.output_condition_id),
        ("registry", &o.registry),
    ] {
        if !v.trim().is_empty() {
            return refuse(key, "the PDF/X output intent is the destination, or the working CMYK without a conversion; leave it empty");
        }
    }
    if o.trapped {
        return refuse("trapped", "this export doesn't trap, so it doesn't mark the file trapped");
    }
    Ok(())
}

/// Whether Output converts into sRGB: the destination [`designcraft_color::cms::SRGB`] with
/// either conversion (an RGB destination has no CMYK numbers to preserve).
pub fn srgb_destination(o: &OutputSettings) -> bool {
    o.conversion != ColorConversion::None && o.destination.trim() == designcraft_color::cms::SRGB
}

/// Whether an export writes RGB only, with no CMYK and no CMYK profile: PDF/A, and an Output
/// conversion into sRGB outside PDF/X (whose output is CMYK).
pub fn rgb_output(opts: &PdfOptions) -> bool {
    opts.standard == Standard::PdfA2b || (srgb_destination(&opts.output) && !opts.standard.is_pdfx())
}

/// Export options.
#[derive(Clone, Debug)]
pub struct PdfOptions {
    /// 0-based absolute page indices to export, in order; `None` = all pages.
    pub pages: Option<Vec<usize>>,
    /// One PDF page per spread (spreads containing any chosen page) instead of per page.
    pub spreads: bool,
    /// Include the bleed around each page: [`Self::bleed_values`], or the document's (`DocSettings::bleed`).
    pub bleed: bool,
    /// This export's own bleed in points (top, bottom, inside, outside); `None` = the document's.
    pub bleed_values: Option<[f64; 4]>,
    /// Include the document's slug area (`DocSettings::slug`): what lies in it is drawn, and the MediaBox takes it in.
    pub slug: bool,
    pub marks: Marks,
    pub standard: Standard,
    /// Write colour and greyscale images whose class's codec is `auto` as JPEG quality 90 when
    /// they have no transparency. A JPEG is passed through unchanged unless it is downsampled or
    /// converted; a CMYK raster (placed, or converted into the Output destination) is never made
    /// JPEG by this alone.
    pub compress_images: bool,
    /// Compression: downsampling and codec per image class ([`check_compression`] lists the
    /// codecs this writer produces). Its `compress_text` is not read here: [`Self::compress`]
    /// carries it.
    pub compression: CompressionSettings,
    /// Output: colour conversion to a CMYK destination or to sRGB, craft-pdf's settings model
    /// ([`check_output`] lists what this export honours).
    pub output: OutputSettings,
    /// Output: the rendering intent of this export's conversions into CMYK (a CMYK destination, and
    /// RGB process colours in PDF/X-1a); `None` takes the colour settings'.
    pub intent: Option<designcraft_color::cms::Intent>,
    /// Flate-compress content streams.
    pub compress: bool,
    /// Title for the metadata; `None` = the document title.
    pub title: Option<String>,
    pub author: Option<String>,
    /// Creation date as Unix seconds (UTC). `None` takes `SOURCE_DATE_EPOCH` when it names a date
    /// a PDF can hold, else the clock (native) / omitted (wasm).
    pub created: Option<i64>,
    /// Tagged PDF: stories become paragraphs in reading order, graphics figures with their alt
    /// text, parent-page items and printer's marks artifacts.
    pub tagged: bool,
    /// Interactive PDF: placed video and sound are embedded and play in Screen annotations.
    pub media: bool,
    /// PDF/X-1a: the resolution (pixels per inch) craft-prepress's flattener rasterizes complex
    /// transparent regions at.
    pub flatten_dpi: f32,
    /// Soft drop shadows drawn as their shadow color through a coverage mask, by item id (spread
    /// items only). Items without one draw the simple offset silhouette.
    pub shadows: std::sync::Arc<std::collections::HashMap<designcraft_doc::ItemId, ShadowMask>>,
}

/// A soft drop shadow's coverage over `rect` (spread coordinates): `width` × `height` greys,
/// 255 = the shadow color at full strength. Its opacity is in the coverage.
#[derive(Clone, Debug, PartialEq)]
pub struct ShadowMask {
    pub rect: designcraft_geom::Rect,
    pub width: u32,
    pub height: u32,
    pub coverage: std::sync::Arc<Vec<u8>>,
}

impl Default for PdfOptions {
    fn default() -> Self {
        Self {
            pages: None,
            spreads: false,
            bleed: false,
            bleed_values: None,
            slug: false,
            marks: Marks::NONE,
            standard: Standard::None,
            compress_images: false,
            compression: CompressionSettings::default(),
            output: OutputSettings::default(),
            intent: None,
            compress: true,
            title: None,
            author: None,
            created: None,
            tagged: false,
            media: false,
            flatten_dpi: 300.0,
            shadows: Default::default(),
        }
    }
}

/// Bytes plus non-fatal warnings (features approximated or dropped).
#[derive(Clone, Debug)]
pub struct ExportReport {
    pub bytes: Vec<u8>,
    pub pages: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PdfError {
    #[error("nothing to export (no pages selected)")]
    NoPages,
    #[error("page {0} does not exist")]
    BadPage(usize),
    #[error("bad page range `{0}`")]
    BadRange(String),
    #[error("PDF writer error: {0}")]
    Write(String),
    /// A setting this writer can't honour.
    #[error("{0}")]
    Unsupported(String),
}

pub type Result<T> = std::result::Result<T, PdfError>;

/// Parse a 1-based page range like `"1-3, 5, 8-"` into 0-based indices (`count` pages in the
/// document). `""` / `"all"` = every page.
pub fn parse_page_range(s: &str, count: usize) -> Result<Vec<usize>> {
    let t = s.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("all") {
        return Ok((0..count).collect());
    }
    let bad = || PdfError::BadRange(s.to_string());
    let num = |v: &str| v.trim().parse::<usize>().map_err(|_| bad());
    let mut out = Vec::new();
    // The pages selected so far, for ranges that overlap (`1-9, 2-8, …`): a set, not a search.
    let mut selected = vec![false; count];
    for part in t.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => {
                let a = if a.trim().is_empty() { 1 } else { num(a)? };
                let b = if b.trim().is_empty() { count } else { num(b)? };
                (a, b)
            }
            None => {
                let v = num(part)?;
                (v, v)
            }
        };
        if a == 0 || b == 0 || a > b {
            return Err(bad());
        }
        for p in a..=b {
            if p > count {
                return Err(PdfError::BadPage(p));
            }
            if let Some(new) = selected.get_mut(p - 1).filter(|s| !**s) {
                *new = true;
                out.push(p - 1);
            }
        }
    }
    Ok(out)
}

impl From<craft_pdf::write::WriteError> for PdfError {
    fn from(error: craft_pdf::write::WriteError) -> Self {
        Self::Write(error.to_string())
    }
}

#[cfg(test)]
mod print_tests;
#[cfg(test)]
mod rtl_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod x1a_tests;

// Run the same public API/output contracts with the unit-only colliding cache hasher as well
// as the production RandomState used by the integration-test executable.
#[cfg(test)]
extern crate self as designcraft_pdf;
#[cfg(test)]
#[path = "../tests/support/image_content_cache_contract.rs"]
mod image_content_cache_collision_exports;
#[cfg(test)]
#[path = "../tests/support/image_fixtures.rs"]
mod image_fixtures;
