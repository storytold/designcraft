//! Evidence-backed source-format observations. No editorial policies are inferred here.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::ops::Range;

use designcraft_doc::{Align, CharProps, Document, Item, ItemId, Leading, PageId, ParaProps, StoryId};
use designcraft_geom::{Affine, Rect};
use serde::Serialize;

mod geometry;
mod layout;

const MAX_PAGES: usize = 1_000;
const MAX_ITEMS: usize = 50_000;
const MAX_SPANS: usize = 50_000;
const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;
const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
const MAX_NAME_BYTES: usize = 4_096;
const MAX_EXCERPT_CHARS: usize = 512;
const MAX_EXAMPLES: usize = 8;
const MAX_WORK: usize = 2_000_000;

#[derive(Serialize)]
pub struct Analysis {
    schema_version: u32,
    layout_evidence_version: u32,
    separator_evidence_version: u32,
    article_evidence_version: u32,
    analyzer_version: &'static str,
    coordinate_system: &'static str,
    range_unit: &'static str,
    limitations: Vec<&'static str>,
    warnings: Vec<String>,
    pages: Vec<PageObservation>,
    stories: Vec<StoryObservation>,
    fonts: Vec<FontObservation>,
    pub candidates: Vec<FormatCandidate>,
}

#[derive(Serialize)]
struct PageObservation {
    page_id: PageId,
    page_number: usize,
    page_address: PageAddress,
    width_pt: f64,
    height_pt: f64,
    margins: designcraft_doc::Margins,
    column_guides: designcraft_doc::Columns,
    elements: Vec<Element>,
    parent_separators: Vec<ParentSeparator>,
    parent_text: Vec<ParentText>,
}

#[derive(Clone, Serialize)]
struct ParentText {
    item_id: ItemId,
    story_id: StoryId,
    kind: &'static str,
    source_scope: &'static str,
    parent_spread_index_0based: usize,
    parent_page_index_0based: usize,
    bounds_pt: [f64; 4],
    text_excerpt: String,
    display_text_status: &'static str,
}

#[derive(Clone, Serialize)]
struct ParentSeparator {
    item_id: ItemId,
    source_scope: &'static str,
    parent_spread_index_0based: usize,
    parent_page_index_0based: usize,
    #[serde(flatten)]
    geometry: geometry::Separator,
}

#[derive(Serialize)]
struct PageAddress {
    document_page_index_0based: usize,
    spread_index_0based: usize,
    page_index_in_spread_0based: usize,
    origin_in_spread_pt: [f64; 2],
    document_page_label: String,
}

#[derive(Clone, Serialize)]
struct Element {
    item_id: ItemId,
    group_id: Option<ItemId>,
    name: String,
    kind: &'static str,
    bounds_pt: [f64; 4],
    object_style: String,
    story_id: Option<StoryId>,
    overrides_parent_item_id: Option<ItemId>,
    text_columns: Option<u32>,
    text_gutter_pt: Option<f64>,
    asset_id: Option<designcraft_doc::AssetId>,
    asset_available: Option<bool>,
    role: Option<&'static str>,
    rendered: Option<FrameMeasurement>,
    separator: Option<geometry::Separator>,
    border_edges: Vec<geometry::Separator>,
    graphic_display: Option<geometry::GraphicDisplay>,
    #[serde(skip)]
    text_transform: Option<Affine>,
    layout: layout::LayoutEvidence,
}

#[derive(Clone, Serialize)]
struct FrameMeasurement {
    line_count: usize,
    story_range: Range<usize>,
    glyph_ink_bounds_pt: Vec<[f64; 4]>,
    glyph_ink_bounds_complete: bool,
    glyph_ink_measurement: &'static str,
    lines: Vec<LineMeasurement>,
    lines_complete: bool,
    columns_pt: Vec<[f64; 4]>,
}

#[derive(Clone, Serialize)]
struct LineMeasurement {
    column_index: u32,
    source_range: Range<usize>,
    paragraph_index: usize,
    bounds_pt: [f64; 4],
    measurement: &'static str,
}

#[derive(Serialize)]
struct StoryObservation {
    story_id: StoryId,
    idml_self: Option<String>,
    frame_ids: Vec<ItemId>,
    text_excerpt: String,
    text_excerpt_truncated: bool,
    text_bytes: usize,
    vertical: bool,
    spans: Vec<FormatSpan>,
    rendered_overset_start: Option<usize>,
    rendered_overset_characters: Option<usize>,
}

#[derive(Serialize)]
struct FormatSpan {
    paragraph_index: usize,
    range: Range<usize>,
    paragraph_style: String,
    character_style: String,
    has_paragraph_overrides: bool,
    has_character_overrides: bool,
    format: SourceFormat,
}

#[derive(Clone, Serialize)]
struct SourceFormat {
    font_family: String,
    font_style: String,
    font_size_pt: f64,
    leading: Leading,
    auto_leading_ratio: f64,
    tracking_per_thousand_em: f64,
    horizontal_scale: f64,
    vertical_scale: f64,
    alignment: Align,
    left_indent_pt: f64,
    right_indent_pt: f64,
    first_line_indent_pt: f64,
    space_before_pt: f64,
    space_after_pt: f64,
}

#[derive(Serialize)]
struct FontObservation {
    source_family: String,
    family_available: bool,
    substituted_with: Option<String>,
}

#[derive(Serialize)]
pub struct FormatCandidate {
    id: String,
    description: String,
    kind: &'static str,
    source: &'static str,
    status: &'static str,
    scope: &'static str,
    strength: Option<&'static str>,
    paragraph_style: String,
    character_style: String,
    format: SourceFormat,
    observed_spans: usize,
    evidence: Vec<Evidence>,
    evidence_truncated: bool,
}

#[derive(Serialize)]
struct Evidence {
    story_id: StoryId,
    paragraph_index: usize,
    range: Range<usize>,
}

fn name(value: &str) -> Result<String, String> {
    if value.len() > MAX_NAME_BYTES {
        return Err("analysis: name exceeds 4096 bytes".into());
    }
    Ok(value.to_owned())
}

fn finite(values: &[f64]) -> Result<(), String> {
    if values.iter().all(|v| v.is_finite()) { Ok(()) } else { Err("analysis: non-finite source geometry or format".into()) }
}

impl SourceFormat {
    fn new(chars: &CharProps, para: &ParaProps) -> Result<Self, String> {
        finite(&[
            chars.size,
            chars.tracking,
            chars.h_scale,
            chars.v_scale,
            para.auto_leading,
            para.left_indent,
            para.right_indent,
            para.first_line_indent,
            para.space_before,
            para.space_after,
        ])?;
        if let Leading::Points(value) = chars.leading {
            finite(&[value])?;
        }
        Ok(Self {
            font_family: name(&chars.font_family)?,
            font_style: name(&chars.font_style)?,
            font_size_pt: chars.size,
            leading: chars.leading,
            auto_leading_ratio: para.auto_leading,
            tracking_per_thousand_em: chars.tracking,
            horizontal_scale: chars.h_scale,
            vertical_scale: chars.v_scale,
            alignment: para.align,
            left_indent_pt: para.left_indent,
            right_indent_pt: para.right_indent,
            first_line_indent_pt: para.first_line_indent,
            space_before_pt: para.space_before,
            space_after_pt: para.space_after,
        })
    }
}

/// Collect document-spread leaves iteratively. Parent-page and anchored content are explicitly
/// excluded in schema v1 rather than assigning them misleading document-page coordinates.
fn elements(doc: &Document, roots: &[std::sync::Arc<Item>], visited: &mut usize, excluded: &HashSet<ItemId>) -> Result<Vec<Element>, String> {
    if roots.len() > MAX_ITEMS {
        return Err("analysis: too many top-level items".into());
    }
    let mut pending: Vec<_> = roots.iter().rev().map(|it| (&**it, Affine::IDENTITY, None, 0usize, false, false)).collect();
    let mut out = Vec::new();
    while let Some((item, parent, group_id, depth, ancestor_locked, ancestor_wrap)) = pending.pop() {
        *visited += 1;
        if *visited > MAX_ITEMS || depth >= 64 {
            return Err("analysis: item count or nesting limit exceeded".into());
        }
        if excluded.contains(&item.id) {
            continue;
        }
        if item.hidden || item.nonprinting || !doc.layer(item.layer).is_some_and(|l| l.visible && l.printable) {
            continue;
        }
        let xf = parent * item.xf;
        finite(&xf.as_coeffs())?;
        finite(&item.wrap.offsets)?;
        if item.is_group() {
            if pending.len().saturating_add(item.children().len()) > MAX_ITEMS {
                return Err("analysis: too many nested items".into());
            }
            for child in item.shown_children().collect::<Vec<_>>().into_iter().rev() {
                pending.push((
                    child,
                    xf,
                    Some(item.id),
                    depth + 1,
                    ancestor_locked || item.locked || doc.layer(item.layer).is_some_and(|layer| layer.locked),
                    ancestor_wrap || item.wrap.mode != designcraft_doc::WrapMode::None,
                ));
            }
            continue;
        }
        let b = xf.transform_rect_bbox(item.inner_bounds());
        let bounds_pt = [b.x0, b.y0, b.x1, b.y1];
        finite(&bounds_pt)?;
        let text = item.text_frame();
        if let Some(tf) = text {
            finite(&[tf.options.gutter])?;
        }
        let graphic = item.graphic();
        out.push(Element {
            item_id: item.id,
            group_id,
            name: name(&item.name)?,
            kind: if text.is_some() {
                "text"
            } else if graphic.is_some() {
                "graphic"
            } else {
                "shape"
            },
            bounds_pt,
            object_style: name(&item.object_style)?,
            story_id: text.map(|tf| tf.story),
            overrides_parent_item_id: item.overrides,
            text_columns: text.map(|tf| tf.options.columns),
            text_gutter_pt: text.map(|tf| tf.options.gutter),
            asset_id: graphic.map(|g| g.asset),
            asset_available: graphic.map(|g| doc.assets.get(&g.asset).is_some_and(|a| !a.data.is_empty())),
            role: None,
            rendered: None,
            separator: geometry::separator(item, xf)?,
            border_edges: geometry::border_edges(item, xf)?,
            graphic_display: geometry::graphic_display(doc, item, xf, group_id.is_some())?,
            text_transform: text.filter(|tf| tf.options.path.is_none()).map(|_| xf * doc.text_local(item)),
            layout: layout::observe(doc, item, ancestor_locked, ancestor_wrap, out.len())?,
        });
    }
    Ok(out)
}

fn check_page(page: &designcraft_doc::Page) -> Result<(), String> {
    finite(&[
        page.width,
        page.height,
        page.x,
        page.margins.top,
        page.margins.bottom,
        page.margins.inside,
        page.margins.outside,
        page.columns.gutter,
    ])?;
    if let Some(positions) = &page.columns.positions {
        if positions.len() > designcraft_doc::MAX_COLUMNS as usize * 2 {
            return Err("analysis: too many custom column positions".into());
        }
        finite(positions)?;
    }
    Ok(())
}

fn page_observations(doc: &Document) -> Result<Vec<PageObservation>, String> {
    let mut pages = Vec::new();
    let mut visited = 0;
    let mut work = 0;
    let mut instances = 0;
    for (spread_index, spread) in doc.spreads.iter().enumerate() {
        let leaves = elements(doc, &spread.items, &mut visited, &HashSet::new())?;
        for (page_index, page) in spread.pages.iter().enumerate() {
            check_page(page)?;
            let mut page_elements = Vec::new();
            for element in &leaves {
                work += 1;
                if work > MAX_WORK {
                    return Err("analysis: page intersection budget exceeded".into());
                }
                let [x0, y0, x1, y1] = element.bounds_pt;
                let visible = element.separator.as_ref().map_or([x0, y0, x1, y1], |s| s.paint_bounds_pt);
                if Rect::new(visible[0], visible[1], visible[2], visible[3]).intersect(page.bounds()).area() <= 0.0 {
                    continue;
                }
                instances += 1;
                if instances > MAX_ITEMS {
                    return Err("analysis: too many page element instances".into());
                }
                let mut local = element.clone();
                local.bounds_pt = [x0 - page.x, y0, x1 - page.x, y1];
                if let Some(separator) = &mut local.separator {
                    separator.translate(page.x);
                }
                for border in &mut local.border_edges {
                    border.translate(page.x);
                }
                if let Some(display) = &mut local.graphic_display {
                    display.translate(page.x);
                }
                local.text_transform = local.text_transform.map(|xf| Affine::translate((-page.x, 0.0)) * xf);
                finite(&local.bounds_pt)?;
                page_elements.push(local);
            }
            let (parent_separators, parent_text) = parent_evidence(doc, spread_index, page_index, &mut visited, &mut work)?;
            pages.push(PageObservation {
                page_id: page.id,
                page_number: pages.len() + 1,
                page_address: PageAddress {
                    document_page_index_0based: pages.len(),
                    spread_index_0based: spread_index,
                    page_index_in_spread_0based: page_index,
                    origin_in_spread_pt: [page.x, 0.0],
                    document_page_label: name(&doc.page_name(pages.len()))?,
                },
                width_pt: page.width,
                height_pt: page.height,
                margins: page.margins,
                column_guides: page.columns.clone(),
                elements: page_elements,
                parent_separators,
                parent_text,
            });
        }
    }
    Ok(pages)
}

fn parent_evidence(
    doc: &Document,
    spread_index: usize,
    page_index: usize,
    visited: &mut usize,
    work: &mut usize,
) -> Result<(Vec<ParentSeparator>, Vec<ParentText>), String> {
    let spread = doc.spreads.get(spread_index).ok_or("analysis: missing spread")?;
    let page = spread.pages.get(page_index).ok_or("analysis: missing page")?;
    if !page.show_parent_items {
        return Ok((Vec::new(), Vec::new()));
    }
    let sr = designcraft_doc::SpreadRef::Doc(spread_index);
    let chain = doc.shown_parent_pages(sr, page_index);
    if chain.len() > MAX_PAGES {
        return Err("analysis: parent chain exceeds 1000 entries".into());
    }
    let excluded = doc.overridden_parent_items(sr, page_index);
    let mut result = Vec::new();
    let mut text = Vec::new();
    for (parent_index, parent_page_index) in chain {
        let Some(parent) = doc.parents.get(parent_index) else { continue };
        let Some(parent_page) = parent.pages.get(parent_page_index) else { continue };
        for item in &parent.items {
            *work += 1;
            if *work > MAX_WORK {
                return Err("analysis: parent intersection budget exceeded".into());
            }
            if excluded.contains(&item.id) || (parent.pages.len() > 1 && parent.page_at_x(item.bounds().center().x) != Some(parent_page_index)) {
                continue;
            }
            for leaf in elements(doc, std::slice::from_ref(item), visited, &excluded)? {
                if let Some(story_id) = leaf.story_id {
                    let [x0, y0, x1, y1] = leaf.bounds_pt;
                    let bounds_pt = [x0 - parent_page.x, y0, x1 - parent_page.x, y1];
                    if Rect::new(bounds_pt[0], y0, bounds_pt[2], y1).intersect(Rect::new(0.0, 0.0, page.width, page.height)).area() > 0.0 {
                        if text.len() >= MAX_ITEMS {
                            return Err("analysis: too many parent text instances".into());
                        }
                        let story = doc.story(story_id).ok_or("analysis: missing parent story")?;
                        text.push(ParentText {
                            item_id: leaf.item_id,
                            story_id,
                            kind: "text",
                            source_scope: "parent_page",
                            parent_spread_index_0based: parent_index,
                            parent_page_index_0based: parent_page_index,
                            bounds_pt,
                            text_excerpt: story.text.chars().take(MAX_EXCERPT_CHARS).collect(),
                            display_text_status: "source_text; dynamic folios/variables not resolved for document page",
                        });
                    }
                }
                for mut separator in leaf.separator.into_iter().chain(leaf.border_edges) {
                    separator.translate(parent_page.x);
                    let r = separator.paint_bounds_pt;
                    if Rect::new(r[0], r[1], r[2], r[3]).intersect(Rect::new(0.0, 0.0, page.width, page.height)).area() <= 0.0 {
                        continue;
                    }
                    if result.len() >= MAX_ITEMS {
                        return Err("analysis: too many inherited separator instances".into());
                    }
                    result.push(ParentSeparator {
                        item_id: leaf.item_id,
                        source_scope: "parent_page",
                        parent_spread_index_0based: parent_index,
                        parent_page_index_0based: parent_page_index,
                        geometry: separator,
                    });
                }
            }
        }
    }
    Ok((result, text))
}

fn validate_story(story: &designcraft_doc::Story, text_bytes: &mut usize) -> Result<(), String> {
    *text_bytes = text_bytes.checked_add(story.text.len()).ok_or("analysis: text size overflow")?;
    if *text_bytes > MAX_TEXT_BYTES || story.paras.len() > MAX_SPANS || story.chars.len() > MAX_SPANS || story.frames.len() > MAX_ITEMS {
        return Err("analysis: text or formatting limit exceeded".into());
    }
    if story.text.bytes().filter(|b| *b == b'\n').count() >= MAX_SPANS {
        return Err("analysis: paragraph limit exceeded".into());
    }
    let mut run_end = 0usize;
    for run in &story.chars {
        run_end = run_end.checked_add(run.len).ok_or("analysis: character run size overflow")?;
        if run_end > story.text.len() || !story.text.is_char_boundary(run_end) {
            return Err("analysis: invalid character run range".into());
        }
    }
    if run_end != story.text.len() {
        return Err("analysis: character formatting does not cover text".into());
    }
    Ok(())
}

fn story_spans(doc: &Document, story: &designcraft_doc::Story, count: &mut usize) -> Result<Vec<FormatSpan>, String> {
    let mut spans = Vec::new();
    let mut runs = story.runs().peekable();
    for (index, range) in story.para_ranges().into_iter().enumerate() {
        let para = story.paras.get(index).ok_or("analysis: paragraph has no format")?;
        let (pp, base) = doc.styles.resolve_para(para);
        // Empty paragraphs have no used text to promote into a format candidate.
        let mut cursor = range.start;
        while cursor < range.end {
            let Some((run, format)) = runs.peek() else { return Err("analysis: character formatting does not cover text".into()) };
            if run.end <= cursor {
                runs.next();
                continue;
            }
            if run.start > cursor {
                return Err("analysis: gap in character formatting".into());
            }
            let end = range.end.min(run.end);
            let segment = cursor..end;
            if story.text.get(segment.clone()).is_none() {
                return Err("analysis: formatting splits a UTF-8 character".into());
            }
            *count += 1;
            if *count > MAX_SPANS {
                return Err("analysis: too many format spans".into());
            }
            let chars = doc.styles.resolve_char(&base, format);
            spans.push(FormatSpan {
                paragraph_index: index,
                range: segment,
                paragraph_style: name(&para.style)?,
                character_style: name(&format.style)?,
                has_paragraph_overrides: !para.para.is_empty() || !para.chars.is_empty(),
                has_character_overrides: !format.over.is_empty(),
                format: SourceFormat::new(&chars, &pp)?,
            });
            cursor = end;
        }
    }
    Ok(spans)
}

fn format_candidates(stories: &[StoryObservation]) -> Result<Vec<FormatCandidate>, String> {
    let mut candidates: BTreeMap<String, FormatCandidate> = BTreeMap::new();
    for story in stories {
        for span in &story.spans {
            let source = &span.format;
            let key = serde_json::to_string(&(&span.paragraph_style, &span.character_style, source)).map_err(|e| e.to_string())?;
            let candidate = candidates.entry(key).or_insert_with(|| FormatCandidate {
                id: String::new(),
                description: format!(
                    "Observed {} / {} at {} pt in paragraph style {}.",
                    source.font_family, source.font_style, source.font_size_pt, span.paragraph_style
                ),
                kind: "observed_format",
                source: "resolved_idml_format",
                status: "needs_review",
                scope: "uploaded_document",
                strength: None,
                paragraph_style: span.paragraph_style.clone(),
                character_style: span.character_style.clone(),
                format: source.clone(),
                observed_spans: 0,
                evidence: Vec::new(),
                evidence_truncated: false,
            });
            candidate.observed_spans += 1;
            if candidate.evidence.len() < MAX_EXAMPLES {
                candidate.evidence.push(Evidence { story_id: story.story_id, paragraph_index: span.paragraph_index, range: span.range.clone() });
            } else {
                candidate.evidence_truncated = true;
            }
        }
    }
    Ok(candidates
        .into_values()
        .enumerate()
        .map(|(i, mut c)| {
            c.id = format!("format-{}", i + 1);
            c
        })
        .collect())
}

fn source_fonts(doc: &Document, stories: &[StoryObservation]) -> Vec<FontObservation> {
    let families: BTreeSet<_> = stories.iter().flat_map(|s| &s.spans).map(|s| &s.format.font_family).collect();
    let fonts = designcraft_fonts::FontDb::global().scoped(doc.font_scope);
    families
        .into_iter()
        .map(|family| FontObservation { source_family: family.clone(), family_available: fonts.has_family(family), substituted_with: None })
        .collect()
}

pub fn extract(doc: &Document, story_ids: &HashMap<String, StoryId>) -> Result<Analysis, String> {
    if doc.page_count() > MAX_PAGES || doc.stories.len() > MAX_ITEMS || story_ids.len() > MAX_ITEMS {
        return Err("analysis: page or story limit exceeded".into());
    }
    let pages = page_observations(doc)?;
    let used_stories: BTreeSet<_> = pages.iter().flat_map(|p| &p.elements).filter_map(|e| e.story_id).collect();
    let mut source_ids = BTreeMap::new();
    for (source, id) in story_ids {
        source_ids.insert(*id, name(source)?);
    }
    let mut stories = Vec::new();
    let mut text_bytes = 0;
    let mut span_count = 0;
    for id in used_stories {
        let story = doc.story(id).ok_or("analysis: text frame references missing story")?;
        validate_story(story, &mut text_bytes)?;
        let spans = story_spans(doc, story, &mut span_count)?;
        let excerpt: String = story.text.chars().take(MAX_EXCERPT_CHARS).collect();
        stories.push(StoryObservation {
            story_id: id,
            idml_self: source_ids.remove(&id),
            frame_ids: story.frames.clone(),
            text_excerpt_truncated: excerpt.len() < story.text.len(),
            text_excerpt: excerpt,
            text_bytes: story.text.len(),
            vertical: story.vertical,
            spans,
            rendered_overset_start: None,
            rendered_overset_characters: None,
        });
    }
    let fonts = source_fonts(doc, &stories);
    let candidates = format_candidates(&stories)?;
    Ok(Analysis {
        schema_version: 1,
        layout_evidence_version: 1,
        separator_evidence_version: 1,
        article_evidence_version: 1,
        analyzer_version: env!("CARGO_PKG_VERSION"),
        coordinate_system: "page-local points; top-left origin; axis-aligned frame bounds; excludes bleed",
        range_unit: "UTF-8 byte offsets into the original story, not the excerpt",
        limitations: vec![
            "Single-document format observations only; no recurring practices or editorial policies inferred.",
            "Roles and article/photo/caption relationships are unresolved; no AI service is called.",
            "Parent-page content is excluded except for separately scoped parent_separators; anchored, table-cell and note content is excluded.",
            "Only visible printable document-spread leaves intersecting a page are included; group clipping is not resolved.",
            "Resolved formats include importer defaults; nested/GREP/line styles and composition-time typography are not expanded.",
            "Rendered measurements use available/substituted fonts and are not verified against a reference PDF.",
            "Separator evidence covers straight axis-aligned stroked paths and thin filled rectangles; semantics remain candidates.",
            "Glyph ink boxes are unclipped composed-outline AABBs, excluding decorations, effects, table cells and text-on-path; incomplete geometry is flagged.",
            "Font availability is checked by family; exact faces and glyph coverage are not certified.",
            "Candidate counts are formatted spans, not independent issues, pages or policy confidence.",
            "IDs are local to this import; evidence links through story/frame IDs to page element bounds.",
            "Layout evidence records source locks/wrap settings and AABB geometry, not editing permissions or confirmed collisions; ancestor wrap contours are not expanded.",
        ],
        warnings: Vec::new(),
        pages,
        stories,
        fonts,
        candidates,
    })
}

impl Analysis {
    pub fn measure(
        &mut self,
        doc: &Document,
        cache: &designcraft_compose::Cache,
        substitutions: &[(String, String)],
        warnings: Vec<String>,
    ) -> Result<(), String> {
        let mut frames = BTreeMap::new();
        let mut ink_budget = geometry::InkBudget::default();
        let mut line_budget = 0usize;
        for story in &mut self.stories {
            let composed = cache.get(doc, story.story_id, None);
            story.rendered_overset_start = composed.overset_at;
            story.rendered_overset_characters = Some(match composed.overset_at {
                Some(start) => doc.story(story.story_id).and_then(|s| s.text.get(start..)).ok_or("analysis: invalid overset range")?.chars().count(),
                None => 0,
            });
            for frame in &composed.frames {
                if frames.len() >= MAX_ITEMS {
                    return Err("analysis: too many composed frames".into());
                }
                let (glyph_ink_bounds_pt, glyph_ink_bounds_complete) = geometry::ink_boxes(&composed, frame, &mut ink_budget)?;
                let mut lines = Vec::new();
                for line in &frame.lines {
                    if line_budget >= MAX_SPANS || frame.vertical {
                        break;
                    }
                    let r = [line.x0.min(line.end_x), line.baseline - line.ascent, line.x0.max(line.end_x), line.baseline + line.descent];
                    finite(&r)?;
                    lines.push(LineMeasurement {
                        column_index: line.column,
                        source_range: line.range.clone(),
                        paragraph_index: line.para,
                        bounds_pt: r,
                        measurement: "composed_line_advance_box; not glyph ink or PDF object order",
                    });
                    line_budget += 1;
                }
                let lines_complete = lines.len() == frame.lines.len() && !frame.vertical;
                frames.insert(
                    frame.frame,
                    FrameMeasurement {
                        line_count: frame.lines.len(),
                        story_range: frame.range.clone(),
                        glyph_ink_bounds_pt,
                        glyph_ink_bounds_complete,
                        glyph_ink_measurement: "composed_glyph_outline_aabb; unclipped; excludes decorations and effects",
                        lines,
                        lines_complete,
                        columns_pt: frame.columns.iter().take(1000).map(|r| [r.x0, r.y0, r.x1, r.y1]).collect(),
                    },
                );
            }
        }
        for page in &mut self.pages {
            for element in &mut page.elements {
                if let Some(measured) = frames.get(&element.item_id) {
                    let mut measured = measured.clone();
                    if let Some(xf) = element.text_transform {
                        for value in &mut measured.glyph_ink_bounds_pt {
                            let rect = xf.transform_rect_bbox(Rect::new(value[0], value[1], value[2], value[3]));
                            *value = [rect.x0, rect.y0, rect.x1, rect.y1];
                            finite(value)?;
                        }
                        for line in &mut measured.lines {
                            let r = line.bounds_pt;
                            let r = xf.transform_rect_bbox(Rect::new(r[0], r[1], r[2], r[3]));
                            line.bounds_pt = [r.x0, r.y0, r.x1, r.y1];
                            finite(&line.bounds_pt)?;
                        }
                        for r in &mut measured.columns_pt {
                            let rect = xf.transform_rect_bbox(Rect::new(r[0], r[1], r[2], r[3]));
                            *r = [rect.x0, rect.y0, rect.x1, rect.y1];
                            finite(r)?;
                        }
                    } else {
                        measured.glyph_ink_bounds_pt.clear();
                        measured.glyph_ink_bounds_complete = false;
                        measured.lines.clear();
                        measured.lines_complete = false;
                        measured.columns_pt.clear();
                    }
                    element.rendered = Some(measured);
                }
            }
        }
        for font in &mut self.fonts {
            font.substituted_with = substitutions.iter().find(|(source, _)| *source == font.source_family).map(|(_, target)| target.clone());
        }
        self.warnings = warnings;
        Ok(())
    }

    pub fn to_json(&self) -> Result<Vec<u8>, String> {
        let mut writer = CappedWriter(Vec::new());
        serde_json::to_writer_pretty(&mut writer, self).map_err(|e| format!("analysis JSON: {e}"))?;
        writer.write_all(b"\n").map_err(|e| e.to_string())?;
        Ok(writer.0)
    }
}

struct CappedWriter(Vec<u8>);

impl Write for CappedWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.len().checked_add(bytes.len()).is_none_or(|n| n > MAX_JSON_BYTES) {
            return Err(std::io::Error::other("analysis exceeds 32 MiB"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
