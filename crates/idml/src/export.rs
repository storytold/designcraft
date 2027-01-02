//! Document → IDML package.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use designcraft_color::{Color, ColorType, GradientKind, SwatchValue, swatch};
use designcraft_doc::{
    CharAttrs, CharFormat, ColumnsKind, Content, Document, Item, ListType, PageSide, ParaAttrs, ParaFormat, Rule, Shape, SpanColumns, Spread, Story,
    TextFrameOptions, story as st,
};
use designcraft_geom::{Affine, PathData};

use crate::base64_encode;
use crate::names::{self, CHAR_BUILTINS, OBJECT_BUILTINS, PARA_BUILTINS, escape_id, num, pt};
use crate::xml::{El, Node, document};

mod common;
mod designmap;
mod fonts_prefs;
mod graphics;
mod item;
mod spread;
mod story;
mod styles;
mod table;
mod text_attrs;

use common::pkg_root;
pub(crate) use common::{tint_value, uid};
use designmap::{CONTAINER, metadata_xmp};
pub(crate) use item::corner_names;
#[cfg(test)]
pub(crate) use item::path_to_uri;

const NO_PARA_ID: &str = "ParagraphStyle/$ID/[No paragraph style]";
/// The default TOC style, written for the first table of contents that has no saved TOC style of
/// its own; an import keeps it as that table's settings, not as a saved style.
const TOC_STYLE_ID: &str = "TOCStyle/$ID/DefaultTOCStyleName";
const TOC_STYLE_NAME: &str = "$ID/DefaultTOCStyleName";
const NO_CHAR_ID: &str = "CharacterStyle/$ID/[No character style]";

/// Export options.
#[derive(Clone, Debug)]
pub struct ExportOptions {
    /// Embed image data in the package (`<Contents>`). When false, images with a known link path
    /// are written as links only.
    pub embed_images: bool,
    /// Resolved neutral densities by ink name (`Cyan`, a spot swatch's name). An ink without an
    /// entry gets its typed density, else its default.
    pub ink_densities: BTreeMap<String, f32>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions { embed_images: true, ink_densities: BTreeMap::new() }
    }
}

/// Export a document as an IDML package (ZIP bytes).
///
/// IDML has one sort key per index topic path. If native references disagree, the first
/// reference serialized for that path supplies its key, including an empty/default key.
/// Later references cannot overwrite it; no synthetic topic names or sort keys are created.
/// Consistent references retain their keys. Conflicting per-reference keys cannot all survive
/// this topic-level representation. This policy also applies to [`export_idml_with`].
pub fn export_idml(doc: &Document) -> Vec<u8> {
    export_idml_with(doc, &ExportOptions::default())
}

/// Export with options, using the index sort-key conflict policy of [`export_idml`].
pub fn export_idml_with(doc: &Document, opts: &ExportOptions) -> Vec<u8> {
    export_idml_report(doc, opts).0
}

/// [`export_idml_with`] and its warnings: an image written as a link only because the export's
/// embedded-image limit was reached is named in one, and so are the document's hyphenation
/// exceptions, broken cell style links and embedded presets (not written to IDML) and next or previous
/// page number markers (written as the current page number), so the package is not silently incomplete.
pub fn export_idml_report(doc: &Document, opts: &ExportOptions) -> (Vec<u8>, Vec<String>) {
    export_with_limit(doc, opts, MAX_EMBEDDED_BYTES)
}

pub(crate) fn export_with_limit(doc: &Document, opts: &ExportOptions, embed_limit: usize) -> (Vec<u8>, Vec<String>) {
    let mut ex = Ex::new(doc, opts);
    ex.embed_limit = embed_limit;
    let parts = ex.build();
    let lost = crate::unwritten(doc);
    let exceptions = lost.hyphenation_exceptions;
    if exceptions > 0 {
        ex.warnings.push(format!("{exceptions} hyphenation exception(s) are not written to IDML: the words they cover can break differently"));
    }
    let presets: usize = doc.presets.0.values().map(Vec::len).sum();
    if presets > 0 {
        ex.warnings.push(format!("{presets} embedded preset(s) are not written to IDML"));
    }
    if crate::unwritten_trap_assignments(doc) > 0 {
        ex.warnings.push("trap preset assignments are not written to IDML".into());
    }
    if lost.broken_cell_links > 0 {
        ex.warnings.push(format!(
            "the broken style link of {} table cell(s) is not written to IDML: the cells follow their table style again when the file is opened",
            lost.broken_cell_links
        ));
    }
    let markers = ex.retyped_page_markers;
    if markers > 0 {
        ex.warnings.push(format!("{markers} next or previous page number marker(s) are written to IDML as the current page number"));
    }
    (zip_parts(&parts), ex.warnings)
}

fn zip_parts(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    craft_idml::write_package(parts).unwrap_or_default()
}

struct Ex<'a> {
    d: &'a Document,
    opts: &'a ExportOptions,
    next: u64,
    swatch_ids: HashMap<String, String>,
    fonts: BTreeMap<String, BTreeSet<String>>,
    /// Item id → (prev frame, next frame) for threaded text frames.
    threads: HashMap<u64, (Option<u64>, Option<u64>)>,
    /// Cross-reference sources written so far: (Self, target anchor).
    xref_sources: Vec<(String, u64)>,
    /// `HyperlinkTextSource`s written into the stories: (Self, index in `Document::hyperlinks`).
    /// A link whose text crosses a paragraph gets one source per paragraph, since the element
    /// nests inside a `ParagraphStyleRange` (#1446).
    link_text_sources: Vec<(String, usize)>,
    /// Index topic path → first serialized sort key; See / See also cross-references.
    index_topics: BTreeMap<Vec<String>, String>,
    index_xrefs: Vec<(Vec<String>, &'static str, String)>,
    /// Bytes of image data written into `<Contents>` so far (see [`MAX_EMBEDDED_BYTES`]).
    embedded: usize,
    embed_limit: usize,
    /// Images written as links because the embed limit was reached (one line per placement).
    warnings: Vec<String>,
    /// Next and previous page number markers written as the current page number.
    retyped_page_markers: usize,
    /// Object style name → whether its chain or `[None]` sets corners, found once per style.
    style_corners: HashMap<String, bool>,
    /// The TOC styles to write, with the stories generated from each.
    toc_styles: Vec<styles::TocOut>,
}

/// Image bytes one export embeds, counting each placement (IDML holds a copy per placement): past
/// it a graphic that has a link of its own is written as that link without its contents (an
/// image with no link is always embedded: it has nowhere else to live).
const MAX_EMBEDDED_BYTES: usize = 512 * 1024 * 1024;

impl<'a> Ex<'a> {
    fn new(d: &'a Document, opts: &'a ExportOptions) -> Self {
        let mut ex = Ex {
            d,
            opts,
            next: d.next_id.saturating_add(0x100),
            swatch_ids: HashMap::new(),
            fonts: BTreeMap::new(),
            threads: HashMap::new(),
            xref_sources: Vec::new(),
            link_text_sources: Vec::new(),
            index_topics: BTreeMap::new(),
            index_xrefs: Vec::new(),
            embedded: 0,
            embed_limit: MAX_EMBEDDED_BYTES,
            warnings: Vec::new(),
            retyped_page_markers: 0,
            style_corners: HashMap::new(),
            toc_styles: styles::toc_styles_out(d),
        };
        ex.assign_swatch_ids();
        for s in d.stories.values() {
            for (i, f) in s.frames.iter().enumerate() {
                let prev = if i > 0 { Some(s.frames[i - 1].0) } else { None };
                let next = s.frames.get(i + 1).map(|f| f.0);
                ex.threads.insert(f.0, (prev, next));
            }
        }
        ex
    }

    fn fresh(&mut self) -> String {
        self.next += 1;
        uid(self.next)
    }

    fn assign_swatch_ids(&mut self) {
        let mut used: HashSet<String> = ["Swatch/None", "Color/Paper", "Color/Black", "Color/Registration"].iter().map(ToString::to_string).collect();
        self.swatch_ids.insert(swatch::NONE.into(), "Swatch/None".into());
        self.swatch_ids.insert(swatch::PAPER.into(), "Color/Paper".into());
        self.swatch_ids.insert(swatch::BLACK.into(), "Color/Black".into());
        self.swatch_ids.insert(swatch::REGISTRATION.into(), "Color/Registration".into());
        for (index, s) in self.d.swatches.iter().enumerate() {
            if self.swatch_ids.contains_key(&s.name) {
                continue;
            }
            // Some readers treat a name-derived tint reference as the base colour. Use an
            // opaque ID and keep the original spelling in the Tint's Name attribute.
            if matches!(s.value, SwatchValue::Tint { .. }) {
                self.swatch_ids.insert(s.name.clone(), format!("Tint/{}", uid(index as u64)));
                continue;
            }
            let kind = match s.value {
                SwatchValue::Gradient { .. } => "Gradient",
                SwatchValue::None => "Swatch",
                _ => "Color",
            };
            let base = format!("{kind}/{}", escape_id(&s.name));
            let mut id = base.clone();
            let mut n = 2;
            while used.contains(&id) {
                id = format!("{base} {n}");
                n += 1;
            }
            used.insert(id.clone());
            self.swatch_ids.insert(s.name.clone(), id);
        }
    }

    fn sw(&self, name: &str) -> String {
        self.swatch_ids.get(name).cloned().unwrap_or_else(|| "Swatch/None".into())
    }

    fn build(&mut self) -> Vec<(String, Vec<u8>)> {
        let d = self.d;
        let mut parts = Vec::new();
        // Stories first (they register fonts).
        let mut story_parts = Vec::new();
        for s in d.stories.values() {
            let name = format!("Stories/Story_{}.xml", uid(s.id.0));
            let el = self.story_el(s);
            story_parts.push((name, document(&pkg_root("Story").child(el))));
        }
        let styles = self.styles_part();
        let mut masters = Vec::new();
        for sp in &d.parents {
            let name = format!("MasterSpreads/MasterSpread_{}.xml", uid(sp.id.0));
            let el = self.spread_el(sp, true);
            masters.push((name, document(&pkg_root("MasterSpread").child(el))));
        }
        let mut spreads = Vec::new();
        for (si, sp) in d.spreads.iter().enumerate() {
            let name = format!("Spreads/Spread_{}.xml", uid(sp.id.0));
            let el = self.spread_el_doc(sp, si);
            spreads.push((name, document(&pkg_root("Spread").child(el))));
        }
        let graphic = self.graphic_part();
        let fonts = self.fonts_part();
        let prefs = self.prefs_part();
        let designmap = self.designmap(&masters, &spreads, &story_parts);

        parts.push(("META-INF/container.xml".to_string(), CONTAINER.as_bytes().to_vec()));
        parts.push(("META-INF/metadata.xml".to_string(), metadata_xmp(d).into_bytes()));
        parts.push(("designmap.xml".to_string(), designmap));
        parts.push(("Resources/Graphic.xml".to_string(), graphic));
        parts.push(("Resources/Fonts.xml".to_string(), fonts));
        parts.push(("Resources/Styles.xml".to_string(), styles));
        parts.push(("Resources/Preferences.xml".to_string(), prefs));
        parts.extend(masters);
        parts.extend(spreads);
        parts.extend(story_parts);
        parts
    }
}
