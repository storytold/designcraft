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
    /// Endnotes of a document without an endnote frame: each reference is written as its number,
    /// superscript, and the endnote's text isn't written. With an endnote frame they are written as
    /// IDML endnotes and not counted.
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
    /// Hyperlinks on the endnote frame's text with some part outside the endnotes' own text (on the heading, a
    /// number or separator, between endnotes): the endnote story is written from the endnotes, so that part isn't
    /// written. A link wholly in one endnote's text is written there and not counted.
    pub endnote_frame_links: usize,
}

impl Unwritten {
    /// Nothing is lost.
    pub fn is_empty(&self) -> bool {
        *self == Unwritten::default()
    }
}

/// Whether story `s`'s endnotes go out as IDML endnotes, their text in the endnote story: `s` is a story of the
/// document (not a table cell's or a footnote's text) other than the endnote story, and the endnote story is there.
/// Otherwise each reference keeps its number as text and the endnote's text isn't written. The export and
/// [`unwritten`] both go by this, so what is counted lost is what isn't written.
pub(crate) fn endnotes_written(d: &designcraft_doc::Document, s: &designcraft_doc::Story) -> bool {
    let Some(esid) = d.endnote_story else { return false };
    s.id != esid && d.stories.contains_key(&esid) && d.stories.get(&s.id).is_some_and(|top| std::ptr::eq(top.as_ref(), s))
}

/// The endnotes in `s`'s footnotes and table cells, and in theirs: never written as IDML endnotes.
fn nested_endnotes(s: &designcraft_doc::Story) -> usize {
    let in_notes = s.notes.iter().map(|n| n.text.endnotes.len().saturating_add(nested_endnotes(&n.text)));
    let in_cells = s.tables.values().flat_map(|t| t.cells.iter()).map(|c| c.text.endnotes.len().saturating_add(nested_endnotes(&c.text)));
    in_notes.chain(in_cells).fold(0, usize::saturating_add)
}

/// A hyperlink on the endnote frame's text, mapped onto the endnotes: by endnote (its story and id), the links (index in
/// `Document::hyperlinks`) with the range of that endnote's text each covers.
pub(crate) type EndnoteFrameLinks = std::collections::HashMap<(designcraft_doc::StoryId, u64), Vec<(usize, std::ops::Range<usize>)>>;

/// The hyperlinks on the endnote frame's text, as ranges of the endnotes' text they cover (written there, inside each
/// endnote's range), and how many have a part that isn't written: outside the endnotes' text, in an endnote that
/// isn't written ([`endnotes_written`]), or on a frame that doesn't show the endnotes as they are.
pub(crate) fn endnote_frame_links(d: &designcraft_doc::Document) -> (EndnoteFrameLinks, usize) {
    let mut mapped = EndnoteFrameLinks::new();
    let Some(esid) = d.endnote_story else { return (mapped, 0) };
    let Some(frame) = d.stories.get(&esid) else { return (mapped, 0) };
    let links: Vec<(usize, std::ops::Range<usize>)> = d
        .hyperlinks
        .iter()
        .enumerate()
        .filter_map(|(i, h)| match &h.source {
            designcraft_doc::HyperlinkSource::Text { story, start, end } if *story == esid && start < end => Some((i, *start..*end)),
            _ => None,
        })
        .collect();
    if links.is_empty() {
        return (mapped, 0);
    }
    let (listed, spans) = d.endnote_text_spans(esid);
    if listed.text != frame.text {
        return (mapped, links.len());
    }
    let written: Vec<_> = spans.iter().filter(|(sid, ..)| d.stories.get(sid).is_some_and(|st| endnotes_written(d, st))).collect();
    let mut partly = 0usize;
    for (i, link) in links {
        let mut covered = 0;
        for (sid, id, span) in &written {
            let (a, b) = (link.start.max(span.start), link.end.min(span.end));
            if a < b {
                covered += b - a;
                mapped.entry((*sid, *id)).or_default().push((i, a - span.start..b - span.start));
            }
        }
        if covered < link.len() {
            partly += 1;
        }
    }
    (mapped, partly)
}

/// The highest number IDML's `StartEndnoteNumberAt` takes (its lowest is 1).
pub(crate) const MAX_ENDNOTE_START: u32 = 100_000;

/// What [`export_idml`] leaves out of `d`. Editorial notes and endnotes are anchored only in
/// stories (not in table cells or footnotes), so the stories are all there is to count; the
/// tables include those nested in cells and footnotes. Hyphenation exceptions, colour profiles,
/// stored output settings, ink settings, removed words and Compose Using belong to the document.
/// Endnotes are lost where [`endnotes_written`] says they aren't written, and in footnotes and
/// table cells.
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
        endnote_frame_links: endnote_frame_links(d).1,
        ..Unwritten::default()
    };
    d.stories.values().fold(all, |u, st| Unwritten {
        editorial_notes: u.editorial_notes.saturating_add(st.editorial.len()),
        endnotes: u.endnotes.saturating_add(if endnotes_written(d, st) { 0 } else { st.endnotes.len() }).saturating_add(nested_endnotes(st)),
        broken_cell_links: u.broken_cell_links.saturating_add(broken_cell_links(&d.styles, st)),
        ..u
    })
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
