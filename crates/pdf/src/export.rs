//! Document → PDF. The item walk mirrors `designcraft-render`'s `draw_spread` / `draw_item`.

#[cfg(test)]
#[path = "registration_tests.rs"]
pub(crate) mod registration_tests;

use std::collections::HashMap;
use std::sync::Arc;

use craft_pdf::write::backend as krilla;
use craft_pdf::write::{self, Metadata, Writer};
use designcraft_color::swatch::{ColorType, SwatchValue};
use designcraft_color::{BlendMode as DcBlend, Color, GradientKind};
use designcraft_compose::Cache;
use designcraft_doc::{AssetId, Content, Document, Item, PageSide, Spread, SpreadRef, StrokeAlign, StrokeType};
use designcraft_geom::kurbo::{PathEl, Shape as _};
use designcraft_geom::{Affine, BezPath, Rect, Vec2, corners};
use krilla::color::{cmyk, luma, rgb};
use krilla::configure::{Archival, PdfVersion};
use krilla::geom::{Path, PathBuilder, Size, Transform};
use krilla::image::Image;
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{Fill, FillRule, LinearGradient, RadialGradient, SpreadMethod, Stop, Stroke, StrokeDash};
use krilla::surface::Surface;
use krilla::tagging::{Artifact, ArtifactType, ContentTag, Identifier, Tag, TagGroup, TagTree};

use crate::color_out::ColorOut;
use crate::{ExportReport, PdfError, PdfOptions, Result, Standard};

mod blank;
mod booklet;
mod color_check;
mod common;
mod graphics;
mod grayscale;
mod guides;
mod images;
mod impose;
mod metadata;
mod page_images;
mod paint;
mod pipeline;
mod raster_pdf;
pub mod sheets;
mod text_marks;
mod walk;

pub use blank::BlankCheck;
pub use booklet::{
    BookletConflict, BookletKind, BookletOptions, BookletPart, BookletPlan, BookletSpread, ConflictCode, ConflictLevel, MAX_BOOKLET_PARTS,
    export_booklet, merge_pdfs, plan_booklet, write_booklet,
};
pub use color_check::check_colors;
use common::TagEntry;
pub(crate) use common::{norm, q, registration, regular, solid_fill, tf, to_path};
use graphics::CoverageImage;
pub use grayscale::{GrayPage, gray_pdf};
pub use guides::{GuideLine, page_guide_lines};
#[cfg(test)]
use images::ConstantImageHasher;
pub(crate) use images::SRGB_ICC;
pub use images::is_monochrome;
use images::{CmykImage, GreyImage, ImageContentCache, OrientedImage, RasterMode, SrgbImage, embedded_icc, icc_for_pdf17, is_grey, is_grey_icc};
pub use impose::Face;
pub(crate) use metadata::civil;
#[cfg(test)]
pub(crate) use pipeline::export_pdf_with_cms;
pub(crate) use pipeline::{MARK_LEN, exported_items, mark_start};
pub use pipeline::{
    Sheet, drawn_children, export_pdf, export_pdf_with_report, item_exported, layer_exported, page_sheets, print_color, sheet_spreads,
    shown_parent_items,
};
pub use raster_pdf::{Mirror, RasterBudget, RasterPdf, RasterRows, RasterSpace, Stamp};
pub use walk::drawn_graphics;
#[cfg(test)]
impl std::hash::Hasher for ConstantImageHasher {
    fn finish(&self) -> u64 {
        0
    }
    fn write(&mut self, _: &[u8]) {}
}

/// An amount of work or memory an export may still spend, in bytes.
pub(crate) struct Budget(u64);

impl Budget {
    pub(crate) const fn new(bytes: u64) -> Self {
        Budget(bytes)
    }

    /// Spend `bytes`; `false` (and nothing spent) when that is more than is left.
    pub(crate) fn take(&mut self, bytes: u64) -> bool {
        match self.0.checked_sub(bytes) {
            Some(left) => {
                self.0 = left;
                true
            }
            None => false,
        }
    }

    /// Return `bytes` taken with [`Budget::take`] that were not used after all.
    pub(crate) fn give_back(&mut self, bytes: u64) {
        self.0 = self.0.saturating_add(bytes);
    }
}

/// An asset's bytes for this export, its name, and whether they are its preview standing in
/// for an unavailable linked file.
pub(crate) type Output = (Arc<Vec<u8>>, String, bool);

pub(crate) struct Exporter<'a> {
    pub doc: &'a Document,
    /// The document's inks with its Ink Manager settings.
    pub(crate) inks: craft_prepress::InkSet,
    pub cache: &'a Cache,
    /// Each story's composition per page it is shown on, for this export: the document doesn't
    /// change while it runs, and asking the cache checks every frame of the story again.
    composed: HashMap<(designcraft_doc::StoryId, Option<usize>), Arc<designcraft_compose::ComposedStory>>,
    pub opts: &'a PdfOptions,
    /// The frames that get a form-field widget: their text isn't drawn as well (#2810). Empty for
    /// an export that adds no fields, such as a booklet.
    pub(crate) field_items: std::collections::HashSet<designcraft_doc::ItemId>,
    /// Current sheet's visible area (spread space) for culling.
    pub clip: Rect,
    pub warnings: Vec<String>,
    drawing_items: Vec<designcraft_doc::ItemId>,
    images: HashMap<AssetId, Option<OrientedImage>>,
    /// Each asset's output bytes, read once per export (`None`: nothing to export, warned once).
    outputs: HashMap<AssetId, Option<Output>>,
    /// Each raster asset's widest placed width in points (see [`Exporter::placed_widths_on`]).
    placed_widths: HashMap<AssetId, f64>,
    // Immutable export options (including rgb_only) leave the bytes, the size, the colour and the choice of compression as
    // the complete conversion key.
    // PDF-page/SVG/media routing precedes this path. Failures remain per AssetId.
    images_by_content: ImageContentCache,
    /// Decoded CMYK TIFF/PSD bytes this export may still read in: each distinct image's samples
    /// stay alive in the finished page (the cache and the PDF writer hold them), so the sum of
    /// many compressed images is bounded as one, not only each by its own decode limit.
    cmyk_decode: Budget,
    /// Font bytes this export may still copy into the PDF writer: it copies a whole font file for
    /// every face it embeds, and a variable font's every distinct setting is a face of its own.
    pub(crate) font_copy: Budget,
    #[cfg(test)]
    image_conversions: usize,
    /// Placed PDFs (embedded as vector pages) and their page counts.
    pdfs: HashMap<(AssetId, Vec<craft_pdf::syntax::object::ObjectIdentifier>), Option<(krilla::pdf::PdfDocument, usize)>>,
    variants: HashMap<(AssetId, Option<Vec<String>>), crate::optional_content::Variant>,
    /// Whether a placed PDF takes the layer choice a placement kept from import, by asset, hidden
    /// layers and named layers: refusals are remembered too, so they aren't prepared again.
    kept_layers: HashMap<(AssetId, Vec<String>, Vec<String>), bool>,
    has_optional_content: bool,
    /// Interactive PDF: the optional content group of each item a button shows or hides, or that
    /// starts hidden (Hidden Until Triggered); the walk draws the item inside it.
    pub(crate) show_groups: HashMap<designcraft_doc::ItemId, krilla::optional_content::OcgId>,
    #[cfg(test)]
    pdf_preparations: usize,
    layer_error: Option<PdfError>,
    /// The PDF version written; placed PDFs must not be newer.
    version: PdfVersion,
    /// Placed PDFs too new to embed in this version ("name is PDF 2.0"): the export fails.
    too_new: Vec<String>,
    /// Parsed placed SVGs.
    svgs: HashMap<AssetId, Option<Arc<craft_pdf::write::svg::Document>>>,
    pub fonts: HashMap<(u32, bool), Option<krilla::text::Font>>,
    pub reverse_cmaps: HashMap<u32, Arc<HashMap<u32, char>>>,
    /// What the pages use of each font in `fonts`, kept only when fonts may be embedded whole.
    pub(crate) used_fonts: HashMap<(u32, bool), crate::text::UsedFont>,
    /// Convert CMYK to RGB (PDF/A: krilla needs a CMYK output profile we don't ship yet).
    pub rgb_only: bool,
    /// Output into sRGB: as `rgb_only`, and spot colours (whatever the Ink Manager says) and
    /// [Registration] are written as process colours, so the file names no ink.
    pub(crate) srgb: bool,
    /// Output: colours and images go into this destination CMYK.
    pub(crate) to_cmyk: Option<Arc<crate::color_out::CmykConverter>>,
    /// PDF/X-1a: RGB process colours converted here with the colour settings' rendering intent and
    /// black point compensation.
    pub(crate) x1a_process: Option<crate::pdfx1a::ProcessConversion>,
    /// The document's colour context, which process colours are converted to RGB with.
    pub(crate) cms: Arc<designcraft_color::cms::Cms>,
    /// Tagged PDF: the structure in reading order (stories gather their frames' content).
    tags: Vec<TagEntry>,
    story_tags: HashMap<designcraft_doc::StoryId, Vec<Identifier>>,
    /// While drawing a story's frame for the structure tree: the story (text runs are tagged
    /// per paragraph, everything else in the frame is an artifact).
    pub(crate) tag_story: Option<designcraft_doc::StoryId>,
    /// Tagged PDF: the group being drawn only gathers objects, so its children are tagged as if
    /// they stood on the spread (stories, figures and artifacts of their own).
    pub(crate) tag_through: bool,
    /// While drawing an object anchored in a story's text (not in a footnote or a cell): that
    /// story and the byte of the object's mark.
    tag_anchor: Option<(designcraft_doc::StoryId, usize)>,
    /// The stories of anchored text frames, by the story they are anchored in, with the byte of
    /// their anchor: the structure tree reads them there.
    anchored_tags: std::collections::BTreeMap<designcraft_doc::StoryId, Vec<(usize, designcraft_doc::StoryId)>>,
    /// While drawing a frame's text: the frame's box in text space, which a gradient on the text
    /// spans (as InDesign lays it across the frame).
    pub(crate) text_area: Option<Rect>,
    /// Marked content of each (story, paragraph index), with the first byte each one shows.
    pub(crate) para_tags: HashMap<(designcraft_doc::StoryId, usize), Vec<ParaTag>>,
}

/// One marked-content run of a paragraph, its first story byte and whether it is a list label.
pub(crate) struct ParaTag {
    pub(crate) first: usize,
    pub(crate) id: Identifier,
    pub(crate) list_label: bool,
}

impl CoverageImage {
    fn new(rgba: &image::RgbaImage) -> Option<Self> {
        let size = rgba.dimensions();
        if size.0 == 0 || size.1 == 0 {
            return None;
        }
        let grey = rgba.pixels().map(|p| ((u16::from(255 - p[0]) * u16::from(p[3]) + 127) / 255) as u8).collect();
        Some(Self { grey: Arc::new(grey), size })
    }

    /// The coverage as a grey JPEG at `quality`, for exports that compress images.
    fn jpeg(&self, quality: u8, interpolate: bool) -> Option<Image> {
        let img = craft_image_codecs::Image::from_u8(self.size.0, self.size.1, craft_image_codecs::ChannelLayout::Gray, self.grey.to_vec()).ok()?;
        let options = craft_image_codecs::EncodeOptions { jpeg_quality: quality, ..Default::default() };
        let buf = craft_image_codecs::encode(&img, craft_image_codecs::Format::Jpeg, &options).ok()?;
        Image::from_jpeg(buf.into(), interpolate).ok()
    }

    /// The coverage at `plan`'s size, as the image would be resampled; as it is when the plan
    /// doesn't resample.
    fn resampled(self, plan: &images::RasterPlan) -> Option<Self> {
        if plan.size.is_none() {
            return Some(self);
        }
        let grey = image::GrayImage::from_raw(self.size.0, self.size.1, Arc::unwrap_or_clone(self.grey))?;
        let out = plan.resample(image::DynamicImage::ImageLuma8(grey))?.into_luma8();
        Some(Self { size: out.dimensions(), grey: Arc::new(out.into_raw()) })
    }

    /// Coverage given directly, one byte per pixel; `None` when the size doesn't match.
    fn from_grey(grey: Arc<Vec<u8>>, size: (u32, u32)) -> Option<Self> {
        let n = usize::try_from(u64::from(size.0) * u64::from(size.1)).ok()?;
        (n > 0 && grey.len() == n).then_some(Self { grey, size })
    }
}

impl krilla::image::CustomImage for CoverageImage {
    fn color_channel(&self) -> &[u8] {
        &self.grey
    }
    fn alpha_channel(&self) -> Option<&[u8]> {
        None
    }
    fn bits_per_component(&self) -> krilla::image::BitsPerComponent {
        krilla::image::BitsPerComponent::Eight
    }
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn icc_profile(&self) -> Option<&[u8]> {
        None
    }
    fn color_space(&self) -> krilla::image::ImageColorspace {
        krilla::image::ImageColorspace::Luma
    }
}

impl RasterMode {
    fn for_standard(standard: Standard) -> Self {
        Self { interpolate: standard == Standard::None, tag_rgb: standard.is_pdfx() }
    }
}

impl SrgbImage {
    fn new(rgba: image::RgbaImage) -> Option<Self> {
        let size = rgba.dimensions();
        let pixels = usize::try_from(size.0).ok()?.checked_mul(usize::try_from(size.1).ok()?)?;
        let mut rgb = Vec::with_capacity(pixels.checked_mul(3)?);
        let mut alpha = Vec::with_capacity(pixels);
        for p in rgba.pixels() {
            rgb.extend_from_slice(&p.0[..3]);
            alpha.push(p.0[3]);
        }
        let alpha = alpha.iter().any(|a| *a < 255).then(|| Arc::new(alpha));
        Some(Self { rgb: Arc::new(rgb), alpha, size })
    }
}

impl krilla::image::CustomImage for SrgbImage {
    fn color_channel(&self) -> &[u8] {
        &self.rgb
    }
    fn alpha_channel(&self) -> Option<&[u8]> {
        self.alpha.as_deref().map(Vec::as_slice)
    }
    fn bits_per_component(&self) -> krilla::image::BitsPerComponent {
        krilla::image::BitsPerComponent::Eight
    }
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn icc_profile(&self) -> Option<&[u8]> {
        Some(SRGB_ICC)
    }
    fn color_space(&self) -> krilla::image::ImageColorspace {
        krilla::image::ImageColorspace::Rgb
    }
}

impl GreyImage {
    /// `None` when `data` isn't grey or can't be decoded.
    fn new(data: &[u8]) -> Option<Self> {
        if !is_grey(data) {
            return None;
        }
        let img = craft_image_codecs::decode(data).ok()?;
        if !img.layout().is_gray() {
            return None;
        }
        let img = img.convert(craft_image_codecs::ChannelLayout::GrayA, craft_image_codecs::SampleType::U8);
        let size = (img.width(), img.height());
        let pixels = usize::try_from(size.0).ok()?.checked_mul(usize::try_from(size.1).ok()?)?;
        if pixels == 0 {
            return None;
        }
        let (mut grey, mut alpha) = (Vec::with_capacity(pixels), Vec::with_capacity(pixels));
        for p in img.data().as_chunks::<2>().0 {
            grey.push(p[0]);
            alpha.push(p[1]);
        }
        let alpha = alpha.iter().any(|a| *a < 255).then(|| Arc::new(alpha));
        let icc = embedded_icc(data).filter(|p| is_grey_icc(p)).map(|p| icc_for_pdf17(Arc::new(p)));
        Some(Self { grey: Arc::new(grey), alpha, size, icc })
    }

    /// A decoded raster whose every pixel is neutral, as grey (its profile already applied).
    /// `None` when a pixel has colour or the raster is empty.
    fn from_neutral(rgba: &image::RgbaImage) -> Option<Self> {
        let size = rgba.dimensions();
        if size.0 == 0 || size.1 == 0 || !rgba.pixels().all(|p| p[0] == p[1] && p[1] == p[2]) {
            return None;
        }
        let grey = rgba.pixels().map(|p| p[0]).collect();
        let alpha = rgba.pixels().any(|p| p[3] < 255).then(|| Arc::new(rgba.pixels().map(|p| p[3]).collect()));
        Some(Self { grey: Arc::new(grey), alpha, size, icc: None })
    }
}

impl krilla::image::CustomImage for GreyImage {
    fn color_channel(&self) -> &[u8] {
        &self.grey
    }
    fn alpha_channel(&self) -> Option<&[u8]> {
        self.alpha.as_deref().map(Vec::as_slice)
    }
    fn bits_per_component(&self) -> krilla::image::BitsPerComponent {
        krilla::image::BitsPerComponent::Eight
    }
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn icc_profile(&self) -> Option<&[u8]> {
        self.icc.as_deref().map(Vec::as_slice)
    }
    fn color_space(&self) -> krilla::image::ImageColorspace {
        krilla::image::ImageColorspace::Luma
    }
}

impl krilla::image::CustomImage for CmykImage {
    fn color_channel(&self) -> &[u8] {
        &self.0.cmyk
    }
    fn alpha_channel(&self) -> Option<&[u8]> {
        self.0.alpha.as_deref()
    }
    fn bits_per_component(&self) -> krilla::image::BitsPerComponent {
        krilla::image::BitsPerComponent::Eight
    }
    fn size(&self) -> (u32, u32) {
        (self.0.width, self.0.height)
    }
    fn icc_profile(&self) -> Option<&[u8]> {
        self.1.as_deref().map(Vec::as_slice)
    }
    fn color_space(&self) -> krilla::image::ImageColorspace {
        krilla::image::ImageColorspace::Cmyk
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod unwind_tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static FAIL_NEXT_SURFACE: Cell<bool> = const { Cell::new(false) };
    }

    // Fail with live backend drawing state, so a missing guard or an unpatched destructor
    // makes the child fail. Thread-local state keeps unrelated export tests independent.
    #[allow(clippy::panic)] // Test-only fault injection exercises recovery with a live surface.
    pub(super) fn inject(surface: &mut krilla::surface::Surface<'_>) {
        if FAIL_NEXT_SURFACE.replace(false) {
            surface.push_transform(&krilla::geom::Transform::from_translate(2.0, 3.0));
            panic!("synthetic export drawing failure");
        }
    }

    #[test]
    fn export_entry_points_recover_in_a_subprocess() {
        const CHILD: &str = "DESIGNCRAFT_PDF_EXPORT_PANIC_PROBE";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "export::unwind_tests::export_entry_points_recover_in_a_subprocess", "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(output.status.success(), "export child failed: {:?}\n{}", output.status, String::from_utf8_lossy(&output.stderr));
            assert!(String::from_utf8_lossy(&output.stdout).contains("all three export entry points recovered"));
            return;
        }
        let doc = Document::new(&designcraft_doc::build::NewDocument { pages: 1, ..Default::default() });
        let cache = Cache::new();
        let source = export_pdf(&doc, &cache, &Default::default()).unwrap();
        let parts = [(source, vec![(612.0, 792.0)])];
        for entry in ["document", "booklet", "merge"] {
            let export = || match entry {
                "document" => export_pdf(&doc, &cache, &Default::default()),
                "booklet" => export_booklet(&doc, &cache, &Default::default()).map(|report| report.bytes),
                _ => merge_pdfs(&parts, None),
            };
            FAIL_NEXT_SURFACE.set(true);
            assert!(matches!(export(), Err(PdfError::Write(message)) if message.contains("synthetic export drawing failure")), "{entry}");
            let fresh = export().unwrap();
            assert!(!craft_pdf::syntax::Pdf::new(Arc::new(fresh)).unwrap().pages().is_empty(), "fresh {entry} export must still work");
        }
        println!("all three export entry points recovered");
    }
}
