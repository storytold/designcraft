//! TOC labels use the frame's local page, just like toc.generate. Only the
//! destination follows a moved group. In particular two identical stale labels
//! must still collide, even if the headings now paint on different pages.
use super::{PageSheets, Sheet, Spans, shown_with};
use crate::export::{Exporter, reaches};
use designcraft_compose::{ComposedStory, FrameText};
use designcraft_doc::{Document, ItemId, ItemLoc, SpreadRef};
use designcraft_geom::{Affine, BezPath, Line, ParamCurve, Rect, Shape};
use std::collections::HashMap;
use std::ops::Range;

pub(super) struct FramePage {
    pub local: usize,
    moved: bool,
    widget: bool,
    loc: ItemLoc,
    first: usize,
    xf: Affine,
}

pub(super) struct Headings<'a> {
    pub pages: HashMap<ItemId, FramePage>,
    sheets: &'a [Sheet],
    index: &'a PageSheets,
}

impl<'a> Headings<'a> {
    pub fn new(ex: &Exporter, sheets: &'a [Sheet], index: &'a PageSheets) -> Self {
        let mut pages = HashMap::new();
        let mut first = 0;
        // Match the generator's Document::find on document spreads. Parent
        // copies and objects embedded in stories aren't independent TOC entries.
        for (si, spread) in ex.doc.spreads.iter().enumerate() {
            let mut loc = ItemLoc { spread: SpreadRef::Doc(si), path: Vec::new() };
            let mut record = |it: &designcraft_doc::Item, parent: Affine, loc: &ItemLoc| {
                if it.is_text_frame() {
                    pages.entry(it.id).or_insert_with(|| FramePage {
                        local: first + spread.page_at_x(it.bounds().center().x).unwrap_or(0),
                        moved: parent != Affine::IDENTITY && spread.pages.len() > 1,
                        widget: ex.field_items.contains(&it.id),
                        loc: loc.clone(),
                        first,
                        xf: parent * it.xf,
                    });
                }
            };
            for (i, it) in spread.items.iter().enumerate() {
                loc.path.push(i);
                walk(it, Affine::IDENTITY, &mut loc, &mut record);
                loc.path.pop();
            }
            first += spread.pages.len();
        }
        Self { pages, sheets, index }
    }

    pub fn destination(&self, doc: &Document, frame: &FramePage, cs: &ComposedStory, spans: &Spans, range: Range<usize>) -> Option<usize> {
        if !frame.moved {
            return Some(frame.local);
        }
        // A heading can continue in a stationary frame, including on the
        // original page. Never redirect on the evidence of a partial heading.
        let mut hits = Vec::new();
        for at in spans.overlapping(range.start, range.end) {
            let ft = &cs.frames[at];
            let Some(place) = self.pages.get(&ft.frame) else { return Some(frame.local) };
            let Some(pages) = self.ink_pages(doc, place, cs, ft, range.clone()) else { return Some(frame.local) };
            hits.extend(pages);
        }
        hits.sort_unstable();
        hits.dedup();
        match hits.as_slice() {
            [] => Some(frame.local),
            [only] => Some(*only),
            _ if hits.contains(&frame.local) => Some(frame.local),
            // Several possible targets, but the old page is definitely blank.
            _ => None,
        }
    }

    fn ink_pages(&self, doc: &Document, place: &FramePage, cs: &ComposedStory, ft: &FrameText, range: Range<usize>) -> Option<Vec<usize>> {
        let loc = &place.loc;
        let SpreadRef::Doc(si) = loc.spread else { return None };
        if place.widget || !shown_with(doc, loc, true) {
            return None;
        }
        let item = doc.item_at(loc)?;
        let xf = place.xf;
        if !xf.is_finite() || xf.determinant().abs() <= 1e-12 {
            return None;
        }
        let mut views = Vec::new();
        for (i, page) in doc.spreads[si].pages.iter().enumerate() {
            let abs = place.first + i;
            let trim = page.bounds();
            let clip = self.index.sheet_of_page(abs).map_or(trim, |s| self.sheets[s].bleed);
            let area = visible_area(doc, loc, trim, clip)?;
            if area.area() > 0. {
                views.push((abs, area));
            }
        }
        let mut hits = Vec::new();
        let mut include = |outline: BezPath| {
            views.retain(|&(abs, area)| {
                if paints(&outline, area) {
                    hits.push(abs);
                    false
                } else {
                    true
                }
            });
        };
        if let Some(pt) = &item.text_frame()?.options.path {
            // Path lettering is not clipped to the path. Keep glyph positions
            // intact and let the painter place just this paragraph's outlines.
            let path = designcraft_geom::corners::apply(&item.path, &item.corners);
            let mut heading = ft.clone();
            heading.lines.retain(|l| l.range.start < range.end && range.start < l.range.end);
            for line in &mut heading.lines {
                line.glyphs.retain(|g| range.contains(&g.byte));
            }
            for (style, outline) in designcraft_compose::path_glyphs(cs, &heading, &path, pt) {
                if cs.styles.get(style as usize)?.fill != designcraft_color::swatch::NONE {
                    include(xf * outline);
                }
            }
        } else {
            let text = xf * doc.text_local(item);
            crate::text::heading_ink(cs, ft, range, |outline| include(text * outline));
        }
        Some(hits)
    }
}

fn walk(it: &designcraft_doc::Item, parent: Affine, loc: &mut ItemLoc, record: &mut impl FnMut(&designcraft_doc::Item, Affine, &ItemLoc)) {
    record(it, parent, loc);
    for (i, child) in it.children().iter().enumerate() {
        loc.path.push(i);
        walk(child, parent * it.xf, loc, record);
        loc.path.pop();
    }
}

/// Apply the painter's sheet culling at every level. A pasted-into frame
/// clips its children, a group does not. Leave unfamiliar clips unresolved.
fn visible_area(doc: &Document, loc: &ItemLoc, mut area: Rect, clip: Rect) -> Option<Rect> {
    let (&top, rest) = loc.path.split_first()?;
    let mut it = doc.spread(loc.spread)?.items.get(top)?.as_ref();
    let mut parent = Affine::IDENTITY;
    for child in rest.iter().map(Some).chain([None]) {
        if it.opacity <= 0. || !reaches(it, parent, clip) {
            return Some(Rect::ZERO);
        }
        parent *= it.xf;
        if it.has_nested_items() {
            let path = parent * designcraft_geom::corners::apply(&it.path, &it.corners);
            let bounds = path.bounding_box();
            if path.segments().count() != 4 || path.area().abs() != bounds.area() {
                return None;
            }
            area = area.intersect(bounds);
        }
        if let Some(&i) = child {
            it = it.children().get(i)?;
        }
    }
    Some(area)
}

/// A contour enters the open rectangle, or the ink surrounds it. Split
/// curves at the edges so a rotated glyph's empty corner doesn't count.
fn paints(path: &BezPath, area: Rect) -> bool {
    if path.is_empty() || path.bounding_box().intersect(area).area() <= 0. {
        return false;
    }
    let inside = |p: designcraft_geom::Point| area.x0 < p.x && p.x < area.x1 && area.y0 < p.y && p.y < area.y1;
    let edges = [
        Line::new((area.x0, area.y0), (area.x1, area.y0)),
        Line::new((area.x1, area.y0), (area.x1, area.y1)),
        Line::new((area.x1, area.y1), (area.x0, area.y1)),
        Line::new((area.x0, area.y1), (area.x0, area.y0)),
    ];
    path.segments().any(|seg| {
        if inside(seg.start()) {
            return true;
        }
        let mut cuts = vec![0., 1.];
        for edge in edges {
            cuts.extend(seg.intersect_line(edge).iter().map(|hit| hit.segment_t));
        }
        cuts.sort_by(f64::total_cmp);
        cuts.windows(2).any(|w| inside(seg.eval((w[0] + w[1]) * 0.5)))
    }) || path.winding(area.center()) != 0
}
