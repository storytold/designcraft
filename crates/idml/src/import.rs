//! IDML package → Document.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use craft_idml::model::{TopLevelKind as TopKind, TopLevelNode};
use designcraft_color::cms::lab;
use designcraft_color::{Color, ColorType, Gradient, GradientKind, GradientStop, Swatch, SwatchValue, swatch};
use designcraft_doc::{
    Asset, AssetId, BaselineGrid, CellRange, CharAttrs, CharFormat, CharRun, CharacterStyle, Columns, ColumnsKind, Content, DirectionalFeather,
    DocSettings, Document, DropShadow, Effects, Fill, GradientFeather, GridAlign, GridRelative, Guide, Item, ItemId, Kerning, LAYER_COLORS, Layer,
    LayerId, ListType, Margins, ObjectStyle, Orientation, Page, PageId, PageSide, ParaAttrs, ParaFormat, ParagraphStyle, ParentInfo, RowHeightMode,
    Rule, Section, Shape, SpanColumns, Spread, SpreadId, Story, StoryId, Stroke, Styles, TabStop, Table, TextFrame, TextFrameOptions, TextWrap,
    story as st,
};
use designcraft_geom::corners::{Corner, CornerOptions};
use designcraft_geom::{Affine, Anchor, PathData, Point, Rect, SubPath};

use crate::names::{self, CHAR_BUILTINS, OBJECT_BUILTINS, PARA_BUILTINS, unescape_id};
use crate::xml::El;
use crate::{IdmlError, Result, sniff_image};

mod document;
mod frame;
mod item;
mod nesting;
mod object_style;
mod package;
mod spread;
mod story;
mod styles;
mod swatches;
mod table;
mod text_attrs;
mod values;

use frame::margins_of_el;
use package::Package;
#[cfg(test)]
pub(crate) use package::{percent_decode, uri_to_path};
use text_attrs::mojikumi_row;
use values::{nums, xmp_date};

/// Whether a story holds a table, footnote, note or anchored item, which `Story::text` leaves
/// out: a frame whose story holds only these still has body content.
fn has_body_objects(nodes: &[craft_idml::model::TextNode]) -> bool {
    use craft_idml::model::TextNode as Node;
    let mut stack: Vec<&Node> = nodes.iter().collect();
    while let Some(node) = stack.pop() {
        match node {
            Node::Table(_) | Node::Item(_) => return true,
            Node::Paragraph(r) | Node::Character(r) => stack.extend(r.children.iter()),
            Node::Container(c) => {
                if matches!(c.name.as_str(), "Footnote" | "Note" | "EndnoteRange") {
                    return true;
                }
                stack.extend(c.children.iter());
            }
            _ => {}
        }
    }
    false
}

fn top_el(node: &TopLevelNode) -> El {
    crate::xml::from_craft(node.to_el())
}

fn top_els_of(top: &[TopLevelNode], kind: TopKind) -> impl Iterator<Item = El> + '_ {
    top.iter().filter(move |node| node.kind == kind).map(top_el)
}

/// Import an IDML package without reading its linked images from disk: this crate never touches
/// the file system, so a caller that wants the links brings its own reader
/// ([`import_idml_with`]). The engine passes one that checks the automation roots.
pub fn import_idml(bytes: &[u8]) -> Result<Document> {
    import_idml_with(bytes, &|_| None)
}

/// Import with a custom reader for linked files (`path` → bytes).
pub fn import_idml_with(bytes: &[u8], read_link: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Document> {
    import_idml_report(bytes, read_link).map(|r| r.document)
}

/// An imported IDML document and what the import could not bring in.
#[derive(Debug)]
pub struct Imported {
    pub document: Document,
    /// One line per problem that did not stop the import (a part listed in `designmap.xml` but
    /// absent from the package, …).
    pub warnings: Vec<String>,
    /// Each story's IDML `Self` → its id in `document`, so a warning that names a story can
    /// point at it.
    pub story_ids: HashMap<String, StoryId>,
    /// Paragraph style name → the lines of `warnings` its own definition gave (its bullet glyph
    /// could not be read), so a caller that takes only some styles reports only theirs.
    pub style_warnings: HashMap<String, Vec<String>>,
    /// Story → the lines of `warnings` about that story alone (its tables set as text because it
    /// runs on a path), so a caller that takes only some stories reports only theirs.
    pub story_warnings: HashMap<StoryId, Vec<String>>,
}

/// Import with a custom reader for linked files, reporting the problems that did not stop it.
pub fn import_idml_report(bytes: &[u8], read_link: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Imported> {
    import_idml_report_with_previews(bytes, read_link, &HashMap::new())
}

/// [`import_idml_report`], with stand-in images for graphics whose file neither the package nor
/// `read_link` provides: `previews` maps a graphic's `Self` to an image (an InDesign document's
/// screen preview of a linked file). The graphic keeps its link, so relinking replaces it.
pub fn import_idml_report_with_previews(
    bytes: &[u8],
    read_link: &dyn Fn(&str) -> Option<Vec<u8>>,
    previews: &HashMap<String, Arc<Vec<u8>>>,
) -> Result<Imported> {
    import_idml_report_with_fonts(bytes, read_link, previews, &|_, _, _| None)
}

/// Finds the character that draws a glyph: (font family, font style, glyph id) → character.
pub type GlyphChar<'a> = &'a dyn Fn(&str, &str, u32) -> Option<char>;

/// [`import_idml_report_with_previews`], with `glyph_char` to turn a bullet InDesign stores as
/// a glyph of a font (`GlyphWithFont`, a Webdings arrow) into the character that draws it (#2620).
/// This crate reads no fonts, so without it such a bullet is drawn as `•` in the text font.
pub fn import_idml_report_with_fonts(
    bytes: &[u8],
    read_link: &dyn Fn(&str) -> Option<Vec<u8>>,
    previews: &HashMap<String, Arc<Vec<u8>>>,
    glyph_char: GlyphChar<'_>,
) -> Result<Imported> {
    import_idml_linked(bytes, read_link, previews, glyph_char, &|_, _| {})
}

/// [`import_idml_report_with_fonts`], passing each asset whose bytes came from `read_link`
/// (together with the link string passed to `read_link`) to `link_asset` as it is imported, so the
/// caller can move its bytes into linked storage instead of holding every linked file in memory at
/// once.
pub fn import_idml_linked(
    bytes: &[u8],
    read_link: &dyn Fn(&str) -> Option<Vec<u8>>,
    previews: &HashMap<String, Arc<Vec<u8>>>,
    glyph_char: GlyphChar<'_>,
    link_asset: &dyn Fn(&str, &mut Asset),
) -> Result<Imported> {
    let mut pkg = Package::open(bytes)?;
    let package = pkg.document()?;
    let root = package.root;
    let top = package.top;
    let mut warnings = package.warnings;
    let mut im = Importer::new(read_link, previews, glyph_char, link_asset);
    if let Some(m) = package.metadata {
        im.created = xmp_date(&m, "xmp:CreateDate");
        im.modified = xmp_date(&m, "xmp:ModifyDate");
        im.indesign_creator = craft_idml::value::xmp_value(&m, "xmp:CreatorTool")
            .or_else(|| craft_idml::value::xmp_value(&m, "xap:CreatorTool"))
            .is_some_and(|v| v.contains("InDesign"));
    }
    im.run(&root, &top)?;
    if im.repaired_tab_lists > 0 {
        warnings.push(format!(
            "tab lists repaired to fit the limits (at most {} stops, finite positions up to {} in, leaders of at most {} characters, one stop per position): {}",
            designcraft_doc::MAX_TAB_STOPS,
            designcraft_doc::MAX_TAB_POSITION / 72.0,
            designcraft_doc::MAX_TAB_LEADER,
            im.repaired_tab_lists,
        ));
    }
    warnings.append(&mut im.warnings);
    let story_ids = im.story_ids.clone();
    let style_warnings = std::mem::take(&mut im.style_warnings);
    let story_warnings = std::mem::take(&mut im.story_warnings);
    // `finish` resolves what needs the whole document (hyperlinks, #1446) and so reports its own
    // warnings; it is called after this append, so they come back with the document.
    let (mut document, finishing) = im.finish(&root).map_err(|e| match e {
        // Without its spread parts there is nothing to open: say which parts were missing.
        IdmlError::Invalid(msg) if !warnings.is_empty() => IdmlError::Invalid(format!("{msg} ({})", warnings.join("; "))),
        e => e,
    })?;
    warnings.extend(finishing);
    warnings.extend(document.fix_parent_bases());
    warnings.extend(document.show_spreads_if_all_hidden());
    // A file can repeat a table's id inside its own cells; commands find tables by id.
    document.repair_table_ids();
    // Region cells were read as [None], with their region's look; they take the name of that
    // region's style, as when a file opens. No link fingerprint of a story exists yet that this could outdate.
    document.name_region_cells();
    document.check().map_err(|e| IdmlError::Invalid(e.to_string()))?;
    Ok(Imported { document, warnings, story_ids, style_warnings, story_warnings })
}

struct ItemCtx {
    /// Self → (story self, prev self, next self)
    threads: Vec<(ItemId, String, String, String)>,
}

/// An IDML value given either as an attribute or inside `<Properties>`, trimmed.
fn attr_or_prop(e: &El, key: &str) -> Option<String> {
    e.get(key).map(|v| v.trim().to_string()).or_else(|| e.prop(key).map(|v| v.trim().to_string())).filter(|v| !v.is_empty())
}

/// Where a hyperlink destination element points, before the pages, items and anchors it names
/// have been read (#1446). A `Hyperlink` names its destination by `Self` and the elements come in
/// any order, so both ends are resolved once the document is complete.
#[derive(Clone, Debug)]
enum PendingDest {
    /// `HyperlinkURLDestination`'s `DestinationURL`; a `mailto:` one is an email link.
    Url(String),
    /// `HyperlinkPageDestination`'s `DestinationPage`, a page's `Self`.
    Page(String),
}

struct Importer<'r> {
    read_link: &'r dyn Fn(&str) -> Option<Vec<u8>>,
    /// Graphic `Self` → stand-in image for a linked file that can't be read.
    previews: &'r HashMap<String, Arc<Vec<u8>>>,
    link_asset: &'r dyn Fn(&str, &mut Asset),
    /// See [`import_idml_report_with_fonts`].
    glyph_char: GlyphChar<'r>,
    /// (family, style, glyph id) → the character `glyph_char` found, or the warning why there is
    /// none, so a font's `cmap` is searched once and not for every paragraph.
    glyph_chars: HashMap<(String, String, u32), std::result::Result<char, String>>,
    /// The bullet glyphs warned about, with no style named taken as Regular, so one glyph is
    /// warned about once; how many there were, for the cap on those lines.
    bullet_warned: HashSet<(String, String, u32)>,
    /// The warning of the last bullet glyph that could not be read, for `style_warnings`.
    bullet_warning: Option<String>,
    /// See [`Imported::style_warnings`].
    style_warnings: HashMap<String, Vec<String>>,
    /// See [`Imported::story_warnings`].
    story_warnings: HashMap<StoryId, Vec<String>>,
    next_id: u64,
    /// Cells every table in this import has reserved. One table is capped, but a file chooses
    /// how many tables it has, so the cap has to be document-wide as well (noted in review).
    table_cells: usize,
    /// Tables whose size the file claimed and did not get, warned about so far. A file chooses
    /// how many tables it has, so a line each is its own flood (noted in review).
    table_warnings: usize,
    /// Whether the file has already been told its tables ran out of cells between them.
    table_budget_spent: bool,
    settings: DocSettings,
    default_margins: Option<(Margins, Columns)>,
    swatches: Vec<Swatch>,
    /// Swatch Self → our swatch name.
    swatch_names: HashMap<String, String>,
    /// Hidden (unnamed) colours by Self.
    hidden_colors: HashMap<String, Color>,
    /// Unnamed swatches (gradients) added on first use.
    hidden_swatches: HashMap<String, Swatch>,
    color_groups: Vec<designcraft_doc::ColorGroup>,
    conditions: Vec<designcraft_doc::Condition>,
    condition_names: HashMap<String, String>,
    inks: designcraft_doc::InkManager,
    stroke_styles: Vec<designcraft_doc::StrokeStyleDef>,
    styles: Styles,
    composite_names: HashMap<String, String>,
    mojikumi_names: HashMap<String, String>,
    kinsoku: HashMap<String, designcraft_doc::cjk::Kinsoku>,
    para_names: HashMap<String, String>,
    char_names: HashMap<String, String>,
    lists: Vec<designcraft_doc::NumberedList>,
    object_names: HashMap<String, String>,
    cell_names: HashMap<String, String>,
    table_names: HashMap<String, String>,
    /// Object style Self → element (attribute fallback for page items).
    object_els: HashMap<String, El>,
    /// Paragraph style Self → element (attribute fallback for partly overridden settings).
    para_els: HashMap<String, El>,
    layers: Vec<Layer>,
    layer_ids: HashMap<String, LayerId>,
    /// The layer of the group (or frame) whose children are being read: IDML gives children no
    /// ItemLayer of their own, they sit on their parent's layer.
    parent_layer: Option<LayerId>,
    stories: BTreeMap<StoryId, Story>,
    story_ids: HashMap<String, StoryId>,
    /// Stories whose file holds text, known before any story is parsed (an anchored frame is
    /// read while its host story is parsed, before a later story is).
    stories_with_text: HashSet<StoryId>,
    /// Empty own stories of frames that took their TextPath's story: dropped after threading
    /// unless some frame still uses them.
    superseded_stories: Vec<StoryId>,
    parents: Vec<Spread>,
    /// Things read but not kept as they were, for the import report.
    warnings: Vec<String>,
    /// Cells whose rotation (Cell Options › Text › Rotation) was not a quarter turn and was set to
    /// the nearest one: cell text turns only by quarter turns.
    off_quarter_rotations: usize,
    parent_ids: HashMap<String, SpreadId>,
    spreads: Vec<Spread>,
    page_index: HashMap<String, usize>,
    item_ids: HashMap<String, ItemId>,
    /// Self ids of page items of a kind the importer does not read (buttons, EPS text, ...), so
    /// an `OverrideList` slot naming one is told apart from an id that names nothing.
    unread_item_ids: HashSet<String>,
    assets: BTreeMap<AssetId, Arc<Asset>>,
    /// Content lookup for `assets`, so each placed graphic doesn't compare against every earlier one.
    asset_index: designcraft_doc::AssetIndex,
    /// Assets read from a link path at a page and crop (with a Bounding Box crop's recorded box,
    /// as bits), along with any SVG viewBox size sniffed from their bytes before linking, so
    /// later placements of that path, page and crop reuse them unread.
    linked_assets: HashMap<(String, u32, designcraft_doc::PdfCrop, Option<[u64; 4]>), (AssetId, Option<(f64, f64)>)>,
    ctx: ItemCtx,
    sections: Vec<Section>,
    footnote_options: designcraft_doc::FootnoteOptions,
    /// Text destination Self → anchor id.
    anchor_ids: HashMap<String, u64>,
    /// Cross-reference source Self → (story, index in its cross-references).
    xref_srcs: HashMap<String, (StoryId, usize)>,
    /// `HyperlinkPageItemSource` Self → the page item's Self (#1446). Items are read after the
    /// hyperlinks are listed, so the names are resolved at the end, in [`Importer::finish`].
    link_item_srcs: HashMap<String, String>,
    /// `HyperlinkTextSource` Self → the story and the byte range of the text it wrapped.
    link_text_srcs: HashMap<String, (StoryId, usize, usize)>,
    /// Hyperlink sources and text destinations found in a table cell's or a footnote's story.
    /// Those are built under `StoryId(0)`, a placeholder that is no story of the document, so a
    /// link recorded against it names a story nothing can look up and offsets into text that is
    /// not there. They are kept apart so the report can say which links were dropped and why,
    /// rather than claiming their source was not a run of text (noted in review).
    nested_link_srcs: std::collections::HashSet<String>,
    nested_anchors: std::collections::HashSet<String>,
    /// A destination element's Self → where it points, as far as its own element says.
    link_dests: HashMap<String, PendingDest>,
    /// Destination Self → element name, for the kinds this importer does not read.
    other_dests: HashMap<String, String>,
    /// Each `Hyperlink`: its name, its source's Self and its destination's Self.
    links: Vec<(String, String, String, bool)>,
    /// Cross-reference format Self → name.
    xref_format_names: HashMap<String, String>,
    xref_formats: Vec<designcraft_doc::XrefFormat>,
    /// Index topic Self → topic path and per-level sort keys; topic cross-references.
    index_topics: HashMap<String, craft_idml::model::IndexTopicPath>,
    index_xrefs: Vec<designcraft_doc::IndexRef>,
    /// The file's text variables (`None`: it defines none) and their Self → index.
    text_vars: Option<Vec<designcraft_doc::vars::TextVariable>>,
    text_var_ids: HashMap<String, usize>,
    /// The Self of each cross-reference page number variable (`XrefPageNumberType`).
    xref_page_vars: HashSet<String>,
    /// Creation and modification times (Unix seconds) from the package metadata.
    created: Option<i64>,
    modified: Option<i64>,
    /// Whether `META-INF/metadata.xml` names InDesign as `CreatorTool`.
    indesign_creator: bool,
    /// Tab lists [`TabStop::sanitized_list`] had to repair (an import warning).
    repaired_tab_lists: usize,
    tocs: Vec<designcraft_doc::Toc>,
    toc_styles: Vec<designcraft_doc::TocStyle>,
}

impl<'r> Importer<'r> {
    fn new(
        read_link: &'r dyn Fn(&str) -> Option<Vec<u8>>,
        previews: &'r HashMap<String, Arc<Vec<u8>>>,
        glyph_char: GlyphChar<'r>,
        link_asset: &'r dyn Fn(&str, &mut Asset),
    ) -> Self {
        let specials: Vec<Swatch> = designcraft_color::default_swatches().into_iter().filter(|s| s.locked).collect();
        let mut swatch_names = HashMap::new();
        swatch_names.insert("Swatch/None".to_string(), swatch::NONE.to_string());
        swatch_names.insert("Color/Paper".to_string(), swatch::PAPER.to_string());
        swatch_names.insert("Color/Black".to_string(), swatch::BLACK.to_string());
        swatch_names.insert("Color/Registration".to_string(), swatch::REGISTRATION.to_string());
        let mut styles = Styles::default();
        // Built-ins are replaced by the file's definitions when present.
        styles.paragraph.iter_mut().for_each(|s| s.based_on = None);
        Importer {
            read_link,
            previews,
            link_asset,
            glyph_char,
            glyph_chars: HashMap::new(),
            bullet_warned: HashSet::new(),
            bullet_warning: None,
            style_warnings: HashMap::new(),
            story_warnings: HashMap::new(),
            next_id: 0,
            table_cells: 0,
            table_warnings: 0,
            table_budget_spent: false,
            settings: DocSettings::default(),
            default_margins: None,
            swatches: specials,
            swatch_names,
            hidden_colors: HashMap::new(),
            hidden_swatches: HashMap::new(),
            color_groups: Vec::new(),
            conditions: Vec::new(),
            condition_names: HashMap::new(),
            inks: Default::default(),
            stroke_styles: Vec::new(),
            styles,
            composite_names: HashMap::new(),
            mojikumi_names: HashMap::new(),
            kinsoku: HashMap::new(),
            para_names: HashMap::new(),
            char_names: HashMap::new(),
            lists: Vec::new(),
            object_names: HashMap::new(),
            cell_names: HashMap::new(),
            table_names: HashMap::new(),
            object_els: HashMap::new(),
            para_els: HashMap::new(),
            layers: Vec::new(),
            layer_ids: HashMap::new(),
            parent_layer: None,
            stories: BTreeMap::new(),
            story_ids: HashMap::new(),
            stories_with_text: HashSet::new(),
            superseded_stories: Vec::new(),
            parents: Vec::new(),
            warnings: Vec::new(),
            off_quarter_rotations: 0,
            parent_ids: HashMap::new(),
            spreads: Vec::new(),
            page_index: HashMap::new(),
            item_ids: HashMap::new(),
            unread_item_ids: HashSet::new(),
            assets: BTreeMap::new(),
            asset_index: designcraft_doc::AssetIndex::new(),
            linked_assets: HashMap::new(),
            ctx: ItemCtx { threads: Vec::new() },
            sections: Vec::new(),
            footnote_options: Default::default(),
            anchor_ids: HashMap::new(),
            xref_srcs: HashMap::new(),
            link_item_srcs: HashMap::new(),
            link_text_srcs: HashMap::new(),
            nested_link_srcs: std::collections::HashSet::new(),
            nested_anchors: std::collections::HashSet::new(),
            link_dests: HashMap::new(),
            other_dests: HashMap::new(),
            links: Vec::new(),
            xref_format_names: HashMap::new(),
            xref_formats: designcraft_doc::xref::default_formats(),
            index_topics: HashMap::new(),
            index_xrefs: Vec::new(),
            text_vars: None,
            text_var_ids: HashMap::new(),
            xref_page_vars: HashSet::new(),
            created: None,
            modified: None,
            indesign_creator: false,
            repaired_tab_lists: 0,
            tocs: Vec::new(),
            toc_styles: Vec::new(),
        }
    }

    fn alloc(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn read_preferences(&mut self, top: &[TopLevelNode]) {
        // Preferences first (page size, facing pages).
        for node in top {
            let e = top_el(node);
            match node.kind {
                TopKind::DocumentPreference => self.doc_prefs(&e),
                TopKind::TransparencyPreference => {
                    if let Some(v) = e.get("BlendingSpace") {
                        self.settings.blend_space = if v == "RGB" { designcraft_doc::BlendSpace::Rgb } else { designcraft_doc::BlendSpace::Cmyk };
                    }
                    if let Some(a) = e.num("GlobalLightAngle") {
                        self.settings.global_light = a;
                    }
                }
                TopKind::TextPreference => {
                    let a = &mut self.settings.advanced_type;
                    for (k, v) in [
                        ("SuperscriptSize", &mut a.superscript_size),
                        ("SuperscriptPosition", &mut a.superscript_position),
                        ("SubscriptSize", &mut a.subscript_size),
                        ("SubscriptPosition", &mut a.subscript_position),
                    ] {
                        if let Some(x) = e.num(k) {
                            *v = x;
                        }
                    }
                }
                TopKind::MarginPreference => {
                    let (m, c) = margins_of_el(&e);
                    self.default_margins = Some((m, c));
                }
                TopKind::ViewPreference => {
                    for (attr, ruler) in [("HorizontalMeasurementUnits", "horizontal"), ("VerticalMeasurementUnits", "vertical")] {
                        let Some(u) = e.get(attr) else { continue };
                        let unit = names::unit_in(u).unwrap_or_else(|| {
                            self.warnings.push(format!("{ruler} ruler units `{u}` are not available; read as points"));
                            designcraft_geom::Unit::Points
                        });
                        if ruler == "horizontal" {
                            self.settings.horizontal_units = unit;
                        } else {
                            self.settings.vertical_units = unit;
                        }
                    }
                    if let Some(v) = e.num("CursorKeyIncrement") {
                        self.settings.keyboard_increment = v;
                    }
                    match e.get("RulerOrigin") {
                        Some("PageOrigin") => self.settings.ruler_origin = designcraft_doc::RulerOrigin::Page,
                        Some("SpineOrigin") => self.settings.ruler_origin = designcraft_doc::RulerOrigin::Spine,
                        Some("SpreadOrigin") => self.settings.ruler_origin = designcraft_doc::RulerOrigin::Spread,
                        _ => {}
                    }
                }
                TopKind::GridPreference => self.grid_prefs(&e),
                TopKind::PasteboardPreference => {
                    if let Some(v) = e.get("PasteboardMargins").map(nums)
                        && v.len() == 2
                        && v[0] >= 0.0
                        && v[1] >= 0.0
                    {
                        self.settings.pasteboard = (v[0], v[1]);
                    }
                }
                _ => {}
            }
        }
    }

    fn read_composite_fonts(&mut self, top: &[TopLevelNode]) {
        for e in top_els_of(top, TopKind::CompositeFont) {
            let name =
                e.get("Name").map(str::to_string).unwrap_or_else(|| unescape_id(e.get("Self").unwrap_or("").trim_start_matches("CompositeFont/")));
            if let Some(id) = e.get("Self") {
                self.composite_names.insert(id.to_string(), format!("CompositeFont/{name}"));
            }
            let entries = e
                .find_all("CompositeFontEntry")
                .map(|c| designcraft_doc::cjk::CompositeFontEntry {
                    name: c.get("Name").unwrap_or("").into(),
                    characters: c.get("CustomCharacters").unwrap_or("").into(),
                    family: c.prop("AppliedFont").as_deref().and_then(names::font_family_in).unwrap_or_default(),
                    style: c.get("FontStyle").unwrap_or("Regular").trim_start_matches("$ID/").into(),
                    // A metric `Document::check` refuses would make the whole file fail to
                    // open, so one that is unusable here falls back to full size / no shift.
                    relative_size: c.num("RelativeSize").map(|v| v / 100.0).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0),
                    horizontal_scale: c.num("HorizontalScale").map(|v| v / 100.0).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0),
                    vertical_scale: c.num("VerticalScale").map(|v| v / 100.0).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0),
                    baseline_shift: c.num("BaselineShift").filter(|v| v.is_finite()).unwrap_or(0.0) / 100.0,
                    scale_option: c.boolean("ScaleOption").unwrap_or(true),
                })
                .collect();
            self.styles.composite_fonts.push(designcraft_doc::cjk::CompositeFont { name, entries });
        }
    }

    fn read_cjk_tables(&mut self, top: &[TopLevelNode]) -> Result<()> {
        for e in top_els_of(top, TopKind::KinsokuTable) {
            if e.get("CantBeginLineChars").is_some() || e.get("CantEndLineChars").is_some() {
                self.kinsoku.insert(
                    e.get("Self").unwrap_or("").into(),
                    designcraft_doc::cjk::Kinsoku {
                        name: e.get("Name").unwrap_or("").into(),
                        no_start: e.get("CantBeginLineChars").unwrap_or("").into(),
                        no_end: e.get("CantEndLineChars").unwrap_or("").into(),
                        inseparable: e.get("CantBeSeparatedChars").unwrap_or("").into(),
                        hanging: e.get("HangingPunctuationChars").unwrap_or("").into(),
                    },
                );
            }
        }
        for e in top_els_of(top, TopKind::MojikumiTable) {
            if let (Some(id), Some(name)) = (e.get("Self"), e.get("Name")) {
                self.mojikumi_names.insert(id.into(), format!("MojikumiTable/{}", unescape_id(name)));
            }
            let overrides = if let Some(list) = e.prop_el("OverrideMojikumiAkiList") {
                list.find_all("OverrideMojikumiAkiType").map(mojikumi_row).collect::<Result<Vec<_>>>()?
            } else {
                Vec::new()
            };
            self.styles.mojikumi_tables.push(designcraft_doc::cjk::MojikumiTable {
                name: unescape_id(e.get("Name").unwrap_or("")),
                based_on: e.get("BasedOnMojikumiSet").unwrap_or("").into(),
                overrides,
            });
        }
        Ok(())
    }

    /// Read the layers. IDML lists them back to front; the document keeps them front to back, and
    /// a document without any gets one.
    fn read_layers(&mut self, top: &[TopLevelNode]) {
        for e in top_els_of(top, TopKind::Layer) {
            let id = LayerId(self.alloc());
            let color = match e.prop_el("LayerColor") {
                Some(c) if c.get("type") == Some("list") => {
                    let v: Vec<f64> = c.find_all("ListItem").filter_map(|i| i.text_content().trim().parse().ok()).collect();
                    if v.len() == 3 { [v[0] as u8, v[1] as u8, v[2] as u8] } else { LAYER_COLORS[0].1 }
                }
                Some(c) => names::layer_color_in(c.text_content().trim()).unwrap_or(LAYER_COLORS[self.layers.len() % LAYER_COLORS.len()].1),
                None => LAYER_COLORS[self.layers.len() % LAYER_COLORS.len()].1,
            };
            self.layers.push(Layer {
                id,
                name: e.get("Name").unwrap_or("Layer").to_string(),
                color,
                visible: e.get("Visible") != Some("false"),
                locked: e.get("Locked") == Some("true"),
                printable: e.get("Printable") != Some("false"),
                show_guides: e.get("ShowGuides") != Some("false"),
                lock_guides: e.get("LockGuides") == Some("true"),
                suppress_wrap_when_hidden: e.get("IgnoreWrap") == Some("true"),
            });
            if let Some(s) = e.get("Self") {
                self.layer_ids.insert(s.to_string(), id);
            }
        }
        // IDML lists layers back to front; `Document::layers` is front to back.
        self.layers.reverse();
        if self.layers.is_empty() {
            let id = LayerId(self.alloc());
            self.layers.push(Layer {
                id,
                name: "Layer 1".into(),
                color: LAYER_COLORS[0].1,
                visible: true,
                locked: false,
                printable: true,
                show_guides: true,
                lock_guides: false,
                suppress_wrap_when_hidden: false,
            });
        }
    }

    /// Read the package's parts into the document: preferences, graphics and styles, the footnote
    /// options (with the custom marks a document label keeps), layers, then spreads and stories.
    fn run(&mut self, root: &craft_idml::model::Values, top: &[TopLevelNode]) -> Result<()> {
        self.read_preferences(top);
        self.read_composite_fonts(top);
        self.read_cjk_tables(top)?;
        self.graphics(top);
        self.styles(top);
        if let Some(e) = top_els_of(top, TopKind::FootnoteOption).next() {
            self.footnote_option(&e);
        }
        self.footnote_marks_label(root);
        if let Some(e) = top_els_of(top, TopKind::EpubExportPreference).next() {
            self.epub_split(&e);
        }
        self.read_layers(top);
        for e in top_els_of(top, TopKind::CrossReferenceFormat) {
            self.xref_format(&e);
        }
        self.read_hyperlinks(top);
        if let Some(ix) = top_els_of(top, TopKind::Index).next() {
            let index = craft_idml::model::IndexDocument::from_el(&crate::xml::to_craft(&ix));
            self.index_topics = index.topics;
            for reference in index.cross_references {
                let target = reference
                    .referenced_topic
                    .as_deref()
                    .and_then(|id| self.index_topics.get(id))
                    .map(|topic| topic.path.join(": "))
                    .unwrap_or_default();
                use designcraft_doc::index::IndexRange as R;
                let range = match reference.reference_type.as_deref() {
                    Some("SeeAlso") | Some("SeeAlsoHerein") => R::SeeAlso(target),
                    _ => R::See(target),
                };
                self.index_xrefs.push(designcraft_doc::IndexRef { topics: reference.from.path, sort: reference.from.sort, range });
            }
        }
        for e in top_els_of(top, TopKind::TextVariable) {
            self.text_variable(&e);
        }
        // Stories (ids first so frames can reference them).
        let mut pending_stories = Vec::new();
        for node in top.iter().filter(|node| node.kind == TopKind::Story) {
            let Some(source) = node.story() else { continue };
            let id = StoryId(self.alloc());
            if let Some(s) = source.values.self_id() {
                self.story_ids.insert(s.to_string(), id);
            }
            if !source.text(|a| text_attrs::ace_char(&a.code().to_string())).is_empty() || has_body_objects(&source.children) {
                self.stories_with_text.insert(id);
            }
            pending_stories.push((id, source.clone()));
        }
        for (id, source) in pending_stories {
            let story = self.story_from_model(id, source, ParaFormat::default());
            self.stories.insert(id, story);
        }
        (self.toc_styles, self.tocs) = self.tocs_of(top);
        self.place_index_xrefs();
        // Cross-references point at their hyperlink's destination.
        for h in top_els_of(top, TopKind::Hyperlink) {
            let (Some(src), Some(dest)) = (h.get("Source"), h.prop("Destination")) else { continue };
            let (Some(&(sid, k)), Some(&target)) = (self.xref_srcs.get(src), self.anchor_ids.get(dest.trim())) else { continue };
            if let Some(x) = self.stories.get_mut(&sid).and_then(|st| st.xrefs.get_mut(k)) {
                Arc::make_mut(x).target = target;
            }
        }
        // Parent spreads: ids first (pages reference other parents).
        let masters: Vec<craft_idml::model::Spread> =
            top.iter().filter(|node| node.kind == TopKind::MasterSpread).filter_map(|node| node.spread().cloned()).collect();
        let mut master_ids = Vec::new();
        for m in &masters {
            let id = SpreadId(self.alloc());
            if let Some(s) = m.values.self_id() {
                self.parent_ids.insert(s.to_string(), id);
            }
            master_ids.push(id);
        }
        let first_parent = self.parents.len();
        for (m, id) in masters.iter().zip(master_ids) {
            let sp = self.spread_from_model(m, id, true);
            self.parents.push(sp);
        }
        // Then their override pairs, once every parent item is registered.
        for (index, m) in masters.iter().enumerate() {
            self.link_parent_page_overrides(first_parent + index, m);
        }
        for model_spread in top.iter().filter(|node| node.kind == TopKind::Spread).filter_map(TopLevelNode::spread) {
            let id = SpreadId(self.alloc());
            let sp = self.spread_from_model(model_spread, id, false);
            self.spreads.push(sp);
        }
        // Sections. A section whose AlternateLayout differs from the one before starts that layout.
        let mut last_layout: Option<String> = None;
        for e in top_els_of(top, TopKind::Section) {
            let Some(start) = e.get("PageStart").and_then(|p| self.page_index.get(p)).copied() else { continue };
            let layout = e.get("AlternateLayout").map(str::trim).filter(|l| !l.is_empty()).map(str::to_string);
            let starts_layout = layout.clone().filter(|l| last_layout.as_ref() != Some(l));
            // A section without one stays in the layout before it.
            last_layout = layout.or(last_layout.take());
            let cont = e.get("ContinueNumbering") != Some("false");
            self.sections.push(Section {
                start,
                start_number: if cont && start > 0 { None } else { Some(e.num("PageNumberStart").unwrap_or(1.0).max(1.0) as u32) },
                style: e.prop("PageNumberStyle").map(|s| names::number_style_in(s.trim())).unwrap_or_default(),
                prefix: e.get("SectionPrefix").unwrap_or("").to_string(),
                marker: e.get("Marker").unwrap_or("").to_string(),
                include_prefix: e.get("IncludeSectionPrefix") == Some("true"),
                layout: starts_layout,
            });
        }
        if self.off_quarter_rotations > 0 {
            let n = self.off_quarter_rotations;
            self.warnings.push(format!("{n} table cell(s) had a rotation that is not a quarter turn; set to the nearest quarter turn"));
        }
        self.sections.sort_by_key(|s| s.start);
        self.sections.dedup_by_key(|s| s.start);
        if self.sections.first().is_none_or(|s| s.start != 0) {
            self.sections.insert(
                0,
                Section {
                    start: 0,
                    start_number: Some(1),
                    style: Default::default(),
                    prefix: String::new(),
                    marker: String::new(),
                    layout: None,
                    include_prefix: false,
                },
            );
        }
        self.link_threads();
        // A frame that took its TextPath's story leaves its own empty story without a frame:
        // drop it unless something else is set in it.
        for sid in std::mem::take(&mut self.superseded_stories) {
            if self.stories.get(&sid).is_some_and(|s| s.frames.is_empty() && s.text.is_empty()) {
                self.stories.remove(&sid);
                self.story_ids.retain(|_, v| *v != sid);
            }
        }
        Ok(())
    }

    /// Hyperlink sources, destinations and the `Hyperlink` elements that join them (#1446), by
    /// name: the pages, page items and anchors they name are read later, so `finish` puts the two
    /// ends together.
    fn read_hyperlinks(&mut self, top: &[TopLevelNode]) {
        for node in top {
            let e = top_el(node);
            let me = || e.get("Self").unwrap_or("").trim().to_string();
            match node.kind {
                TopKind::HyperlinkUrlDestination => {
                    if let Some(u) = attr_or_prop(&e, "DestinationURL") {
                        self.link_dests.insert(me(), PendingDest::Url(u));
                    }
                }
                TopKind::HyperlinkPageDestination => {
                    if let Some(pg) = attr_or_prop(&e, "DestinationPage") {
                        self.link_dests.insert(me(), PendingDest::Page(pg));
                    }
                }
                TopKind::HyperlinkPageItemSource => {
                    if let Some(it) = attr_or_prop(&e, "SourcePageItem") {
                        self.link_item_srcs.insert(me(), it);
                    }
                }
                TopKind::Hyperlink => {
                    if let (Some(src), Some(dest)) = (attr_or_prop(&e, "Source"), attr_or_prop(&e, "Destination")) {
                        let name = e.get("Name").unwrap_or("").trim().to_string();
                        self.links.push((name, src, dest, xsd_true(e.get("Visible"))));
                    }
                }
                // A destination kind this importer does not read (an external page, say): kept
                // by name so a link dropped for it can say what it led to.
                TopKind::HyperlinkOtherDestination => {
                    self.other_dests.insert(me(), e.local().to_string());
                }
                _ => {}
            }
        }
    }

    /// Topic cross-references (See / See also) become markers at the start of the first story
    /// with text, and the hyperlink text ranges recorded for that story move along with them.
    fn place_index_xrefs(&mut self) {
        let index_xrefs = std::mem::take(&mut self.index_xrefs);
        if !index_xrefs.is_empty() {
            let mut moved = None;
            if let Some((&sid, st)) = self.stories.iter_mut().find(|(_, s)| !s.text.is_empty()) {
                let before = st.text.len();
                for r in index_xrefs.into_iter().rev() {
                    st.insert_index_ref(0, r);
                }
                moved = Some((sid, st.text.len().saturating_sub(before)));
            }
            // The markers go in at the start of the story, so every byte range already recorded
            // for it moved along by what they added. The hyperlink step reads those ranges after
            // this, and a range left unshifted covered different text than the run it came from
            // (noted in review).
            if let Some((sid, shift)) = moved.filter(|(_, n)| *n > 0) {
                for (story, start, end) in self.link_text_srcs.values_mut() {
                    if *story == sid {
                        *start += shift;
                        *end += shift;
                    }
                }
            }
        }
    }

    /// The document's hyperlinks, put together from the sources, destinations and `Hyperlink`
    /// elements the package listed (#1446). Called once the pages, page items and text anchors
    /// they name have been read. A link whose source or destination is not in the file is
    /// dropped: a source that names no item is nothing to click, and a destination that resolves
    /// to nothing would be a link that goes nowhere.
    fn hyperlink_list(&mut self) -> Vec<designcraft_doc::Hyperlink> {
        use designcraft_doc::{HyperlinkDest as D, HyperlinkSource as S};
        let mut out: Vec<designcraft_doc::Hyperlink> = Vec::new();
        for (name, src, dest, visible) in std::mem::take(&mut self.links) {
            // A cross-reference's source is its own kind and is joined to its anchor elsewhere.
            if self.xref_srcs.contains_key(&src) {
                continue;
            }
            let label = if name.is_empty() { src.clone() } else { name.clone() };
            let source = if let Some(item) = self.link_item_srcs.get(&src) {
                let Some(&id) = self.item_ids.get(item) else {
                    let item = item.clone();
                    self.warnings.push(format!("hyperlink {label}: its page item {item} is not in the package, so the link was dropped"));
                    continue;
                };
                S::Item { id }
            } else if let Some(&(story, start, end)) = self.link_text_srcs.get(&src) {
                S::Text { story, start, end }
            } else if self.nested_link_srcs.contains(&src) {
                self.warnings.push(format!(
                    "hyperlink {label}: its source is text in a table cell or a footnote, which this importer cannot link yet, so the link was dropped"
                ));
                continue;
            } else {
                self.warnings.push(format!("hyperlink {label}: its source {src} is not a page item or a run of text, so the link was dropped"));
                continue;
            };
            let dest = match self.link_dests.get(&dest) {
                Some(PendingDest::Url(u)) => match u.strip_prefix("mailto:") {
                    // `hyperlink.create` keeps an email address as one, so a `mailto:` URL is
                    // read back as the email link it was written from.
                    Some(address) if !address.is_empty() => D::Email(address.to_string()),
                    _ => D::Url(u.clone()),
                },
                Some(PendingDest::Page(pg)) => match self.page_index.get(pg) {
                    Some(&i) => D::Page(i),
                    None => {
                        self.warnings.push(format!("hyperlink {label}: it leads to a page that is not in the package, so the link was dropped"));
                        continue;
                    }
                },
                // A `HyperlinkTextDestination` has no entry of its own: it sits in a story and is
                // named straight by its `Self`, as a cross-reference names its anchor.
                None if self.nested_anchors.contains(&dest) => {
                    self.warnings.push(format!(
                        "hyperlink {label}: it leads to text in a table cell or a footnote, which this importer cannot point at yet, so the link was dropped"
                    ));
                    continue;
                }
                None => match (self.anchor_ids.get(&dest), self.other_dests.get(&dest)) {
                    (Some(&id), _) => D::Anchor(id),
                    // A kind InDesign writes and this importer does not read yet: say which,
                    // rather than report it as missing from the package.
                    (None, Some(kind)) => {
                        let kind = kind.clone();
                        self.warnings.push(format!("hyperlink {label}: a {kind} is not read yet, so the link was dropped"));
                        continue;
                    }
                    (None, None) => {
                        self.warnings.push(format!("hyperlink {label}: its destination {dest} is not in the package, so the link was dropped"));
                        continue;
                    }
                },
            };
            let name = if name.is_empty() { dest.label() } else { name };
            out.push(designcraft_doc::Hyperlink { id: self.alloc(), name, source, dest, visible });
        }
        out
    }

    /// The finished document, and the warnings raised while finishing it.
    fn finish(mut self, root: &craft_idml::model::Values) -> Result<(Document, Vec<String>)> {
        let title = root.get("Name").map(|n| n.trim_end_matches(".indd").to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Untitled".into());
        if self.spreads.is_empty() {
            return Err(IdmlError::Invalid("document has no spreads".into()));
        }
        self.settings.lists = std::mem::take(&mut self.lists);
        self.clear_inherited_drop_cap_styles();
        // Make sure built-in paragraph styles exist and are first.
        let mut d = Document {
            title,
            file_info: Default::default(),
            settings: self.settings.clone(),
            spreads: std::mem::take(&mut self.spreads).into_iter().map(Arc::new).collect(),
            parents: std::mem::take(&mut self.parents).into_iter().map(Arc::new).collect(),
            layers: std::mem::take(&mut self.layers),
            stories: std::mem::take(&mut self.stories).into_iter().map(|(k, v)| (k, Arc::new(v))).collect(),
            styles: Arc::new(std::mem::take(&mut self.styles)),
            swatches: std::mem::take(&mut self.swatches),
            color_groups: std::mem::take(&mut self.color_groups),
            conditions: std::mem::take(&mut self.conditions),
            inks: std::mem::take(&mut self.inks),
            color_profiles: Default::default(),
            stroke_styles: std::mem::take(&mut self.stroke_styles),
            presets: Default::default(),
            preflight_state: Default::default(),
            articles: vec![],
            xml: Default::default(),
            endnote_options: Default::default(),
            endnote_story: None,
            sections: std::mem::take(&mut self.sections),
            assets: std::mem::take(&mut self.assets),
            hyperlinks: self.hyperlink_list(),
            data_merge: Default::default(),
            bookmarks: vec![],
            user_words: vec![],
            removed_words: vec![],
            hyphenation_exceptions: vec![],
            dictionaries: Default::default(),
            tocs: std::mem::take(&mut self.tocs),
            toc_styles: std::mem::take(&mut self.toc_styles),
            text_variables: self.text_vars.take().unwrap_or_else(designcraft_doc::vars::defaults),
            footnote_options: std::mem::take(&mut self.footnote_options),
            xref_formats: std::mem::take(&mut self.xref_formats),
            index: None,
            created: self.created.unwrap_or_else(designcraft_doc::vars::now),
            modified: self.modified.unwrap_or(0),
            next_id: self.next_id,
            id_floor: Default::default(),
            cell_style_direct: true,
            font_scope: 0,
            alpha_outlines: Vec::new(),
            laid_parents: 0,
        };
        // A link from a frame anchored in text is kept -- it is in the document and goes back out
        // to IDML -- but PDF export finds a link's frame among the spreads' items, where an
        // anchored frame is not, so the PDF would leave it out without a word. Say so here.
        for h in &d.hyperlinks {
            if let designcraft_doc::HyperlinkSource::Item { id } = h.source
                && d.find(id).is_none()
            {
                self.warnings.push(format!(
                    "hyperlink {}: its source is a frame anchored in text, which PDF export cannot place yet, so the PDF will not have this link",
                    h.name
                ));
            }
        }
        if let [x, y] = root.get("ZeroPoint").map(nums).unwrap_or_default()[..]
            && let Some(zp) = d.clamp_zero_point([x, y])
        {
            d.settings.zero_point = zp;
        }
        // Cross-reference text the format generates exactly is generated again; any other was
        // typed over it and is kept (needs the destinations, resolved above).
        d.drop_generated_xref_text();
        restore_nested_footnotes(&mut d, root, &self.story_ids);
        // A label's notes nest at most MAX_NOTE_DEPTH deep: deeper ones go into the deepest
        // note's text, as export wrote them.
        let folded = d.fold_deep_notes();
        if folded > 0 {
            self.warnings.push(designcraft_doc::notes::deep_notes_warning(folded));
        }
        Ok((d, std::mem::take(&mut self.warnings)))
    }
}

/// Nested footnotes DesignCraft wrote out for InDesign (marks and forced line breaks, see
/// `Footnote::flattened`) and kept whole in a document label: each footnote whose text still reads
/// as it was written (not edited in InDesign) gets its nested notes back. The label names each by
/// its place among its story's footnotes; a footnote added or removed before it in InDesign moves
/// it, so one no longer at its place is found by its written-out text, when exactly one footnote
/// of the story reads so and no other entry wants that text. A footnote counts as unedited only if
/// its formatting is as written too, and it holds as many objects: a footnote InDesign reformatted
/// keeps its formatting, written out. Edited footnotes, and ones that can't be told apart, stay
/// written out. A restored footnote's objects are the ones the import read (with its ids and
/// assets), in the order they were written; note ids are made unique again afterwards.
fn restore_nested_footnotes(d: &mut Document, root: &craft_idml::model::Values, story_ids: &HashMap<String, StoryId>) {
    let Some(value) = root
        .properties
        .iter()
        .filter(|p| p.local() == "Label")
        .flat_map(|l| l.children("KeyValuePair"))
        .find(|kv| kv.attr("Key") == Some(names::NESTED_FOOTNOTES_LABEL))
        .and_then(|kv| kv.attr("Value"))
    else {
        return;
    };
    let Ok(serde_json::Value::Array(entries)) = serde_json::from_str::<serde_json::Value>(value) else { return };
    // (story, saved place, written-out text, the note's text with its nested notes, the note as written out)
    let mut wanted: Vec<(StoryId, usize, String, designcraft_doc::Story, designcraft_doc::Story)> = Vec::new();
    for e in entries {
        let (Some(sid), Some(k), Some(flat)) = (
            e.get("story").and_then(serde_json::Value::as_str).and_then(|s| story_ids.get(s)).copied(),
            e.get("index").and_then(serde_json::Value::as_u64).and_then(|k| usize::try_from(k).ok()),
            e.get("flat").and_then(serde_json::Value::as_str),
        ) else {
            continue;
        };
        let Some(Ok(text)) = e.get("text").cloned().map(serde_json::from_value::<designcraft_doc::Story>) else { continue };
        // Without the written-out formatting an edit to it can't be told, so the footnote stays written out.
        let Some(Ok(written)) = e.get("written").cloned().map(serde_json::from_value::<designcraft_doc::Story>) else { continue };
        // The saved note writes out as many objects as were written, so each restored object has one the import read.
        if text.check().is_ok() && written.text == flat && objects_written_out(&mut text.clone()) == written.objects.len() {
            wanted.push((sid, k, flat.to_owned(), text, written));
        }
    }
    // Reads, and looks, as written out: the same text, character and paragraph formatting, and number of objects.
    let as_written = |n: &designcraft_doc::Story, written: &designcraft_doc::Story| {
        n.text == written.text && n.paras == written.paras && n.runs().eq(written.runs()) && n.objects.len() == written.objects.len()
    };
    let reads = |d: &Document, sid: StoryId, k: usize, written: &designcraft_doc::Story| {
        d.story(sid).and_then(|st| st.notes.get(k)).is_some_and(|n| as_written(&n.text, written))
    };
    // Each footnote still at its saved place first, then the moved ones by their text.
    let mut taken: Vec<(StoryId, usize)> = Vec::new();
    let mut placed: Vec<Option<usize>> = wanted.iter().map(|(sid, k, _, _, written)| reads(d, *sid, *k, written).then_some(*k)).collect();
    taken.extend(wanted.iter().zip(&placed).filter_map(|((sid, ..), at)| at.map(|k| (*sid, k))));
    for i in 0..wanted.len() {
        if placed[i].is_some() {
            continue;
        }
        let (sid, _, flat, _, written) = &wanted[i];
        // Another entry still looking for the same text could be either footnote.
        let rivals = wanted.iter().zip(&placed).enumerate().any(|(j, ((s, _, f, ..), at))| j != i && at.is_none() && s == sid && f == flat);
        let count = d.story(*sid).map_or(0, |st| st.notes.len());
        let mut found = (0..count).filter(|&k| !taken.contains(&(*sid, k)) && reads(d, *sid, k, written));
        if let (Some(k), None, false) = (found.next(), found.next(), rivals) {
            placed[i] = Some(k);
            taken.push((*sid, k));
        }
    }
    for ((sid, _, _, mut text, _), at) in wanted.into_iter().zip(placed) {
        if let Some(note) = at.and_then(|k| d.story_mut(sid).and_then(|st| st.notes.get_mut(k))) {
            // The objects as the import read them, which carry its own item and asset ids, in place of the saved ones.
            let mut read = note.text.objects.iter().cloned();
            each_object_written_out(&mut text, 1, &mut |o| {
                if let Some(r) = read.next() {
                    *o = r;
                }
            });
            Arc::make_mut(note).text = text;
        }
    }
    d.fix_note_ids();
}

/// Calls `f` on each object of `st` and its nested notes in the order `Footnote::flattened` writes them out: the
/// text's own, then each note's (its text's, then its own nested notes'), to `MAX_NOTE_DEPTH`. `depth` is `st`'s.
fn each_object_written_out(st: &mut designcraft_doc::Story, depth: usize, f: &mut dyn FnMut(&mut Arc<designcraft_doc::AnchoredObject>)) {
    for o in &mut st.objects {
        f(o);
    }
    if depth >= designcraft_doc::MAX_NOTE_DEPTH {
        return;
    }
    for n in &mut st.notes {
        each_object_written_out(&mut Arc::make_mut(n).text, depth + 1, f);
    }
}

/// How many objects `st` and its nested notes write out ([`each_object_written_out`]).
fn objects_written_out(st: &mut designcraft_doc::Story) -> usize {
    let mut n = 0;
    each_object_written_out(st, 1, &mut |_| n += 1);
    n
}

/// `xsd:boolean` writes true as `true` or `1`, with whitespace around it collapsed.
pub(crate) fn xsd_true(v: Option<&str>) -> bool {
    matches!(v.map(str::trim), Some("true" | "1"))
}
