//! IDML (InDesign Markup Language) interchange: [`export_idml`] and [`import_idml`].
//!
//! Implemented clean-room from the public IDML File Format Specification and from inspecting
//! IDML packages exported from synthetic documents. An IDML package is a ZIP whose first entry is
//! an uncompressed `mimetype`, followed by `designmap.xml` (the root `Document` element that
//! includes the other parts) and the `Resources/`, `MasterSpreads/`, `Spreads/` and `Stories/`
//! parts.
//!
//! ## Coordinates
//! DesignCraft spreads have their origin at the top-left of the first page (y down). IDML spread
//! coordinates have their origin at the binding spine (facing pages) or the spread centre
//! (single-sided documents), vertically centred on the pages; pages are placed by their
//! `ItemTransform` and every page item's geometry is `PathGeometry` in inner coordinates mapped by
//! `ItemTransform` (inner → parent). Export maps `xf_idml = T(-origin) · xf`; import computes the
//! page rectangles from the page transforms and maps back.
//!
//! ## Supported subset
//! Swatches (process/spot CMYK, RGB and Lab colours, tints, linear/radial gradients), paragraph,
//! character and object styles (with `BasedOn` and style groups), fonts, document preferences
//! (page size, facing pages, bleed/slug, margins and columns including dragged column positions,
//! units, grids), ruler guides, layers, sections,
//! parent (master) spreads and applied parents, page override pairs linking local copies to parent
//! items (including grouped copies and deleted overrides), spreads and pages, page items (`TextFrame`,
//! `Rectangle`, `Oval`, `Polygon`, `GraphicLine`, `Group`) with fill/stroke, corner options, text
//! frame options (with column rules), text wrap, transparency (opacity, blend mode, drop shadow,
//! feather, gradient feather, directional feather, inner shadow, outer glow, inner glow, bevel and
//! emboss, satin), images (embedded `Contents` or linked), stories with paragraph/character style ranges and local overrides, special
//! characters and breaks, text threading, ruler and liquid guides, and stored page liquid rules.
//!
//! ## TODO (ignored on import / not written on export)
//! - Tables, footnotes, anchored/inline objects, notes, tracked changes, hyperlinks, index and
//!   cross-reference markers, text variables, conditions, XML structure (`XML/*` parts).
//! - Parent-of-parent page mapping beyond `AppliedMaster`, alternate layouts, liquid object constraints.
//! - Nested/GREP/line styles, bullets & numbering details (number format), OpenType
//!   feature flags, paragraph borders, grid alignment, custom dashed stroke styles; column rule
//!   stroke type and overprint.
//! - Mixed inks, gradient stop opacity, gradient feather stops between the first and last, its
//!   midpoints and highlight, directional feather angle, noise, choke and shape mode, stroke/fill/content transparency, EPS/PDF/AI placed graphics (imported as images when the data is available),
//!   clipping paths, compound-path fill rules.
//! - Placed PDFs: the page (`PageNumber`) and crop choice (`PDFCrop`) round-trip, and
//!   `GraphicBounds` span the chosen box. Where that box sits on the page needs the PDF parsed,
//!   which this crate doesn't do: the engine finds it after import (`file.openIdml`), and when the
//!   PDF's data isn't available the page's crop box fills `GraphicBounds`. For the content crops
//!   (`CropContentVisibleLayers`, `CropContentAllLayers`), `GraphicBounds` are the box in the PDF
//!   page's user space (x0, y0, x1, y1, y up), which can be larger than what the page draws:
//!   import keeps it on the asset (`Asset::pdf_recorded_box`), and export writes it back with the
//!   graphic's transform onto it. A content crop with no box recorded, or one that doesn't hold
//!   the page's drawing, is the bounds of what the page draws: its paths, text and images, each
//!   cut to the clip in force.
//! - Unknown elements are ignored; nothing is preserved opaquely for round-trip yet.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod arabic;
mod cjk;
mod export;
mod import;
mod names;
mod ruby;
mod xml;

#[cfg(test)]
mod tests;

pub use craft_idml::is_idml;
pub use craft_idml::value::{base64_decode, base64_encode};
pub use export::{ExportOptions, export_idml, export_idml_report, export_idml_with};
pub use import::{
    GlyphChar, Imported, import_idml, import_idml_linked, import_idml_report, import_idml_report_with_fonts, import_idml_report_with_previews,
    import_idml_with,
};

/// What an IDML package can't keep of a document (see [`unwritten`]): a save that writes IDML
/// loses it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unwritten {
    /// Editorial notes (Type › Notes): not written at all.
    pub editorial_notes: usize,
    /// Endnotes: their text stays in the endnote frame as plain text, numbers included, but the
    /// references and the notes themselves are gone.
    pub endnotes: usize,
    /// User hyphenation exceptions: not written at all, so the words they cover can break
    /// differently when the package is opened again.
    pub hyphenation_exceptions: usize,
    /// Table cells whose broken link to a cell style of their table style ([`Cell::unlinked`]) is
    /// gone: IDML can't say it, so the cells follow that style again when the package is opened.
    ///
    /// [`Cell::unlinked`]: designcraft_doc::Cell::unlinked
    pub broken_cell_links: usize,
    /// The document's colour profiles and intents (Edit › Assign Profiles), and images whose
    /// Image Color Settings use the document default profile: not written, so the package opens
    /// untagged and those images read their embedded profiles.
    pub color_profiles: bool,
    /// Output settings kinds stored with the document (`pdfExport`, `print`): not written at all.
    pub output_settings: usize,
    /// Print and density settings of inks without a spot swatch (a placed graphic's inks): IDML
    /// keeps ink settings only on an ink definition, which these don't have.
    pub ink_settings: usize,
    /// Words the document's dictionary removes: not written, so they are spelled correctly again
    /// when the package is opened.
    pub removed_words: usize,
    /// Compose Using is other than both lists: not written, so the package composes with both.
    pub compose_using: bool,
    /// Named presets kept in the document (a preflight profile): not written.
    pub presets: usize,
    /// Pages assigned a trap preset, or `[No Trap Preset]`: not written, so every page uses `[Default]`.
    pub trap_assignments: usize,
    /// Explicit proportions of radial gradient fills and strokes on items or object styles:
    /// IDML writes no such independent proportion, so a reopened gradient uses the item's box.
    pub radial_gradient_aspects: usize,
}

impl Unwritten {
    /// Nothing is lost.
    pub fn is_empty(&self) -> bool {
        *self == Unwritten::default()
    }
}

/// What [`export_idml`] leaves out of `d`. Editorial notes and endnotes are anchored only in
/// stories (not in table cells or footnotes), so the stories are all there is to count; the
/// tables include those nested in cells and footnotes. Hyphenation exceptions, colour profiles,
/// stored output settings, ink settings, removed words, Compose Using, presets and their assignment to pages belong to the document.
/// Explicit radial gradient proportions can belong to any placed item or object style.
pub fn unwritten(d: &designcraft_doc::Document) -> Unwritten {
    let document_default = || {
        d.placed_items()
            .iter()
            .filter_map(|it| it.graphic())
            .chain(d.cell_graphics())
            .any(|g| g.color.as_ref().is_some_and(|c| c.profile == designcraft_doc::ImageProfile::DocumentDefault))
    };
    let color_profiles = !d.color_profiles.is_empty() || document_default();
    let output = &d.settings.output;
    let all = Unwritten {
        hyphenation_exceptions: d.hyphenation_exceptions.len(),
        color_profiles,
        output_settings: usize::from(output.pdf_export.is_some()) + usize::from(output.print.is_some()),
        ink_settings: unwritten_ink_settings(d),
        removed_words: d.removed_words.len(),
        compose_using: !d.settings.compose_using.is_both(),
        presets: d.presets.0.values().map(Vec::len).sum(),
        trap_assignments: unwritten_trap_assignments(d),
        radial_gradient_aspects: unwritten_radial_gradient_aspects(d),
        ..Unwritten::default()
    };
    d.stories.values().fold(all, |u, st| Unwritten {
        editorial_notes: u.editorial_notes.saturating_add(st.editorial.len()),
        endnotes: u.endnotes.saturating_add(st.endnotes.len()),
        broken_cell_links: u.broken_cell_links.saturating_add(broken_cell_links(&d.styles, st)),
        ..u
    })
}

/// Count the explicit, usable ellipse proportions of radial gradients, including those kept in
/// object styles (even if no item currently uses the style). Ordinary box-relative gradients and
/// stale proportions on a non-radial swatch do not lose an active radial setting.
fn unwritten_radial_gradient_aspects(d: &designcraft_doc::Document) -> usize {
    let radial = d
        .swatches
        .iter()
        .filter_map(|swatch| match &swatch.value {
            designcraft_color::SwatchValue::Gradient { gradient } if gradient.kind == designcraft_color::GradientKind::Radial => {
                Some(swatch.name.as_str())
            }
            _ => None,
        })
        .collect::<std::collections::HashSet<_>>();
    if radial.is_empty() {
        return 0;
    }
    let lost = |swatch: &str, aspect: Option<f64>| aspect.is_some_and(designcraft_doc::Fill::is_usable_radial_aspect) && radial.contains(swatch);
    let items = d
        .placed_items()
        .iter()
        .map(|it| usize::from(lost(&it.fill.swatch, it.fill.radial_aspect)) + usize::from(lost(&it.stroke.swatch, it.stroke.radial_aspect)))
        .sum::<usize>();
    items
        + d.styles
            .object
            .iter()
            .map(|style| {
                usize::from(style.fill.as_ref().is_some_and(|f| lost(&f.swatch, f.radial_aspect)))
                    + usize::from(style.stroke.as_ref().is_some_and(|s| lost(&s.swatch, s.radial_aspect)))
            })
            .sum::<usize>()
}

/// How many trap preset assignments the IDML writer leaves out: one for each document page that has
/// one.
pub(crate) fn unwritten_trap_assignments(d: &designcraft_doc::Document) -> usize {
    d.pages().filter(|(_, _, page)| page.assigned_trap_preset().is_some()).count()
}

/// How many ink settings the IDML writer leaves out: those of inks that are neither a process ink
/// nor a spot swatch.
pub(crate) fn unwritten_ink_settings(d: &designcraft_doc::Document) -> usize {
    d.inks
        .inks
        .iter()
        .filter(|i| {
            !designcraft_doc::is_process_ink(&i.name)
                && !d.swatch(&i.name).is_some_and(|s| {
                    matches!(s.value, designcraft_color::swatch::SwatchValue::Color { color_type: designcraft_color::ColorType::Spot, .. })
                })
        })
        .count()
}

/// The cells of `st`'s tables whose broken link a package loses: those a cell style of their table
/// style would format without it. Any other cell reads back as it was.
fn broken_cell_links(styles: &designcraft_doc::Styles, st: &designcraft_doc::Story) -> usize {
    let in_table = |t: &designcraft_doc::Table| -> usize {
        let nested: usize = t.cells.iter().map(|c| broken_cell_links(styles, &c.text)).sum();
        if !t.cells.iter().any(|c| c.unlinked) {
            return nested;
        }
        let (style, owners) = (styles.table_style_of(t), t.owners());
        let relinked = t.positions().zip(&t.cells).zip(owners).filter(|&(((r, c), cell), owner)| {
            let regions = || designcraft_doc::CellChain::build(&styles.cell, &style, t, r, c, None, false);
            cell.unlinked && owner == (r, c) && !regions().styles.is_empty()
        });
        nested + relinked.count()
    };
    let tables: usize = st.tables.values().map(|t| in_table(t)).sum();
    tables + st.notes.iter().map(|n| broken_cell_links(styles, &n.text)).sum::<usize>()
}

/// The IDML package mimetype (content of the first, stored `mimetype` entry).
pub const MIMETYPE: &str = craft_idml::MIMETYPE;
/// The DOM version written to every part.
pub const DOM_VERSION: &str = craft_idml::DOM_VERSION;

#[derive(Debug, thiserror::Error)]
pub enum IdmlError {
    #[error("not an IDML package: {0}")]
    NotIdml(String),
    #[error("IDML part {part}: {msg}")]
    Part { part: String, msg: String },
    #[error("invalid IDML document: {0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, IdmlError>;

/// MIME and size metadata for a placed image, delegated to the shared format registry and image
/// boundary. The application keeps its EPS proxy pixel-size policy and types a PDF-compatible
/// Illustrator file (one starting with `%PDF`) as `application/pdf`, overriding the registry's MIME.
pub(crate) fn sniff_image(b: &[u8]) -> (Option<&'static str>, Option<(u32, u32)>) {
    let Some(format) = craft_file_formats::detect("", b) else { return (None, None) };
    let mime = if format == craft_file_formats::Format::Illustrator && b.starts_with(b"%PDF") { Some("application/pdf") } else { format.mime_type() };
    let pixels = if format == craft_file_formats::Format::Eps {
        designcraft_images::eps_pixel_size(b)
    } else if mime.is_some_and(|mime| mime.starts_with("image/")) {
        designcraft_images::pixel_size(b)
    } else {
        None
    };
    (mime, pixels)
}
