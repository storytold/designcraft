//! Font substitutions in the text drawn by a PDF export, rather than unused document fonts.

use std::collections::HashSet;

use designcraft_compose::{Cache, ComposedStory, FrameText};
use designcraft_doc::{Content, Document, Item, PageSide, Story};
use designcraft_geom::{Affine, Rect};
use designcraft_pdf::{PdfOptions, drawn_children, item_exported, layer_exported, shown_parent_items};

use crate::cmd::fonts::{FontTally, describe_fonts};

pub(super) fn warnings(d: &Document, cache: &Cache, opts: &PdfOptions, pages: Option<&[usize]>) -> Vec<String> {
    let mut used = FontTally::new();
    for page in 0..d.page_count() {
        if pages.is_some_and(|pages| !pages.contains(&page)) {
            continue;
        }
        let Some((si, pi)) = d.page_loc(page) else { continue };
        let sp = &d.spreads[si];
        let pg = &sp.pages[pi];
        let mut area = pg.bounds();
        if opts.bleed {
            let [top, bottom, inside, outside] = d.settings.bleed.map(|b| b.max(0.0));
            let (left, right) = if pg.side == PageSide::Left { (outside, inside) } else { (inside, outside) };
            area = Rect::new(area.x0 - left, area.y0 - top, area.x1 + right, area.y1 + bottom);
        }
        let mut scan = Scan { d, cache, page: None, area, seen: HashSet::new(), used: &mut used };
        for it in sp.items.iter().filter(|it| d.layer(it.layer).is_some_and(layer_exported)) {
            scan.item(it, Affine::IDENTITY, 0);
        }
        // A parent story is composed with the page's markers and variables, as in the writer.
        for (xf, it) in shown_parent_items(d, si, pi) {
            scan.page = Some(page);
            scan.item(it, xf, 0);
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

struct Scan<'a> {
    d: &'a Document,
    cache: &'a Cache,
    page: Option<usize>,
    area: Rect,
    seen: HashSet<designcraft_doc::ItemId>,
    used: &'a mut FontTally,
}

impl Scan<'_> {
    fn item(&mut self, it: &Item, parent: Affine, depth: usize) {
        // Match the writer's depth/cycle guard, and do not inspect hidden descendants.
        if depth >= 64 || !item_exported(it) || !self.seen.insert(it.id) {
            return;
        }
        let bounds = parent.transform_rect_bbox(it.bounds());
        if bounds.intersect(self.area).area() <= 0.0 {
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
                self.text(story, &cs, frame, xf * self.d.text_local(it), depth + 1);
            }
        }
    }

    fn text(&mut self, story: &Story, composed: &ComposedStory, frame: &FrameText, xf: Affine, depth: usize) {
        if depth >= 64 {
            return;
        }
        // Composition resolved overlays, generated labels and composite entries before fallback.
        // Its visible glyphs retain the requested font separately from the actual fallback face.
        let mut clusters = HashSet::new();
        for glyph in frame.lines.iter().flat_map(|line| &line.glyphs).filter(|g| g.visible) {
            let Some(style) = composed.styles.get(glyph.style as usize) else { continue };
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
        for note in &frame.notes {
            if let (Some(source), Some(f)) = (story.note(note.id), note.text.frames.first()) {
                self.text(&source.text, &note.text, f, xf * Affine::translate(note.origin.to_vec2()), depth + 1);
            }
        }
        for table in &frame.tables {
            for cell in &table.cells {
                if let (Some(source), Some(f)) = (story.tables.get(&table.table).and_then(|t| t.cell(cell.row, cell.col)), cell.text.frames.first()) {
                    self.text(&source.text, &cell.text, f, xf * Affine::translate(cell.origin.to_vec2()), depth + 1);
                }
            }
        }
        for object in &frame.objects {
            self.item(&object.object.item, xf * Affine::translate(object.origin.to_vec2()), depth);
        }
    }
}
