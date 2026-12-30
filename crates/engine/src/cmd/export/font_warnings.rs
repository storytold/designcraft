//! Font substitutions in the text drawn by a PDF export, rather than unused document fonts.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

use designcraft_compose::{Cache, ComposedStory, FrameText};
use designcraft_doc::{Content, Document, Item, Story};
use designcraft_geom::{Affine, Rect, Shape as _, corners};
use designcraft_pdf::{PdfOptions, drawn_children, glyph_ink_bounds, item_exported, layer_exported, sheet_clips, shown_parent_items};

use crate::cmd::fonts::{FontTally, describe_fonts};

pub(super) fn warnings(d: &Document, cache: &Cache, opts: &PdfOptions) -> Vec<String> {
    let mut used = FontTally::new();
    let mut styles = HashMap::new();
    for (si, area) in sheet_clips(d, opts) {
        let sp = &d.spreads[si];
        let mut scan = Scan { d, cache, page: None, area, seen: HashSet::new(), used: &mut used, styles: &mut styles };
        for it in sp.items.iter().filter(|it| d.layer(it.layer).is_some_and(layer_exported)) {
            scan.item(it, Affine::IDENTITY, 0);
        }
        // PDF walks every parent-page instance in the spread, clipped by the actual sheet.
        for pi in 0..sp.pages.len() {
            scan.page = Some(d.first_page_of_spread(si) + pi);
            scan.seen.clear();
            for (xf, it) in shown_parent_items(d, si, pi) {
                scan.item(it, xf, 0);
            }
        }
    }
    let mut seen = HashSet::new();
    describe_fonts(d, used)
        .into_iter()
        .filter_map(|f| {
            if f.missing {
                Some(format!("Missing font: {} {} (using {} {})", f.family, f.style, f.resolved_family, f.resolved_style))
            } else if f.style_missing {
                Some(format!("Missing font style: {} {} (using {} {})", f.family, f.style, f.resolved_family, f.resolved_style))
            } else {
                None
            }
        })
        .filter(|w| seen.insert(w.clone()))
        .collect()
}

// A story can span many sheets. Notes, cells and parent-page instances can share a story id
// but have different style tables, so use the composition itself as the key. Keep a weak
// reference to prevent address reuse after cache eviction without retaining the laid-out text.
struct WarningStyles {
    _owner: Weak<ComposedStory>,
    missing: Vec<bool>,
}

struct Scan<'a> {
    d: &'a Document,
    cache: &'a Cache,
    page: Option<usize>,
    area: Rect,
    seen: HashSet<designcraft_doc::ItemId>,
    used: &'a mut FontTally,
    styles: &'a mut HashMap<*const ComposedStory, WarningStyles>,
}

impl Scan<'_> {
    fn overlaps(area: Rect, bounds: Rect) -> bool {
        // An uncertain envelope is retained; exclusion requires finite, disjoint bounds.
        ![bounds.x0, bounds.y0, bounds.x1, bounds.y1].into_iter().all(f64::is_finite) || bounds.intersect(area).area() > 0.0
    }

    fn item(&mut self, it: &Item, parent: Affine, depth: usize) {
        // Match the writer's depth/cycle guard, and do not inspect hidden descendants.
        if depth >= 64 || !item_exported(it) || !self.seen.insert(it.id) {
            return;
        }
        // Match the writer's item cull before applying the finer text-ink exclusion.
        let shadow = &it.effects.drop_shadow;
        let grow = it.stroke.extent() + 2.0 + if shadow.on { shadow.distance.abs() + shadow.size.abs() } else { 0.0 };
        let bounds = parent.transform_rect_bbox(it.bounds()).inflate(grow, grow);
        if !Self::overlaps(self.area, bounds) {
            return;
        }
        let xf = parent * it.xf;
        for child in drawn_children(it) {
            self.item(child, xf, depth + 1);
        }
        if it.has_nested_items() {
            return;
        }
        if let Content::Text(tf) = &it.content {
            let cs = self.cache.get(self.d, tf.story, self.page);
            if let (Some(frame), Some(story)) = (cs.frame(it.id), self.d.story(tf.story)) {
                if let Some(path_type) = &tf.options.path {
                    // Exactly the corner-adjusted path and placement passed to PDF path_glyphs.
                    let path = if it.corners.is_none() { it.path.to_bezpath() } else { corners::apply(&it.path, &it.corners) };
                    let styles: HashSet<u32> = designcraft_compose::path_glyphs(&cs, frame, &path, path_type)
                        .into_iter()
                        .filter(|(_, ink)| !ink.elements().is_empty() && Self::overlaps(self.area, xf.transform_rect_bbox(ink.bounding_box())))
                        .map(|(style, _)| style)
                        .collect();
                    self.text(story, &cs, frame, xf, depth + 1, Some(&styles));
                } else {
                    self.text(story, &cs, frame, xf * self.d.text_local(it), depth + 1, None);
                }
            }
        }
    }

    fn text(
        &mut self,
        story: &Story,
        composed: &Arc<ComposedStory>,
        frame: &FrameText,
        xf: Affine,
        depth: usize,
        path_styles: Option<&HashSet<u32>>,
    ) {
        if depth >= 64 {
            return;
        }
        // Composition resolved overlays, generated labels and composite entries before fallback.
        // Its visible glyphs retain the requested font separately from the actual fallback face.
        // Available exact faces never yield a substitution warning: do not outline their glyphs
        // just for diagnostics. This is the same scoped availability test as describe_fonts.
        let warning_styles = self.styles.entry(Arc::as_ptr(composed)).or_insert_with(|| {
            let db = designcraft_fonts::FontDb::global().scoped(self.d.font_scope);
            WarningStyles {
                _owner: Arc::downgrade(composed),
                missing: composed.styles.iter().map(|style| !db.has_style(&style.requested_family, &style.requested_style)).collect(),
            }
        });
        let mut clusters = HashSet::new();
        for (line, glyph) in frame.lines.iter().flat_map(|line| line.glyphs.iter().map(move |g| (line, g))) {
            if !glyph.visible
                || warning_styles.missing.get(glyph.style as usize) != Some(&true)
                || (path_styles.is_none() && (glyph.sx <= 0.0 || glyph.sy <= 0.0))
            {
                continue;
            }
            let Some(style) = composed.styles.get(glyph.style as usize) else { continue };
            let shown = match path_styles {
                Some(styles) => styles.contains(&glyph.style),
                None => glyph_ink_bounds(glyph, style, line.baseline, frame.vertical)
                    .is_some_and(|b| Self::overlaps(self.area, xf.transform_rect_bbox(b))),
            };
            if !shown {
                continue;
            }
            let mut rendered = [0; 4];
            let text = match glyph.generated_text.as_deref() {
                Some(text) => text,
                None if glyph.len > 0 && clusters.insert((glyph.style, glyph.byte, glyph.len)) => {
                    story.text.get(glyph.byte..glyph.byte.saturating_add(glyph.len)).unwrap_or("")
                }
                None if glyph.len == 0 => glyph.rendered_char.encode_utf8(&mut rendered),
                None => continue,
            };
            if !text.is_empty() {
                let used = self.used.entry((style.requested_family.clone(), style.requested_style.clone())).or_default();
                used.0 += text.chars().count();
                used.1.extend(text.chars());
            }
        }
        // The writer draws only path_glyphs for path text, not the ordinary frame's nested content.
        if path_styles.is_some() {
            return;
        }
        for note in &frame.notes {
            if let (Some(source), Some(f)) = (story.note(note.id), note.text.frames.first()) {
                self.text(&source.text, &note.text, f, xf * Affine::translate(note.origin.to_vec2()), depth + 1, None);
            }
        }
        for table in &frame.tables {
            for cell in &table.cells {
                if let (Some(source), Some(f)) = (story.tables.get(&table.table).and_then(|t| t.cell(cell.row, cell.col)), cell.text.frames.first()) {
                    self.text(&source.text, &cell.text, f, xf * Affine::translate(cell.origin.to_vec2()), depth + 1, None);
                }
            }
        }
        for object in &frame.objects {
            self.item(&object.object.item, xf * Affine::translate(object.origin.to_vec2()), depth);
        }
    }
}
