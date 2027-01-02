//! TOC labels use the page of the frame's bounds under its groups, just like
//! toc.generate. The destination follows the painted letters, which in a moved
//! group can be on another page than the bounds' centre.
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
                        local: first + spread.page_at_x(it.bounds_under(parent).unwrap_or_default().center().x).unwrap_or(0),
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

    pub fn destination<'b>(
        &'b self,
        doc: &Document,
        clips: &mut AncestorClips<'b>,
        frame: &FramePage,
        cs: &ComposedStory,
        spans: &Spans,
        range: Range<usize>,
    ) -> Option<usize> {
        if !frame.moved && spans.overlapping(range.start, range.end).len() <= 1 {
            return Some(frame.local);
        }
        // A heading can continue in a stationary frame, including on the
        // original page. Never redirect on the evidence of a partial heading.
        let mut hits = Vec::new();
        let mut undrawn = false;
        for at in spans.overlapping(range.start, range.end) {
            let ft = &cs.frames[at];
            let Some(place) = self.pages.get(&ft.frame) else {
                undrawn = true;
                continue;
            };
            match self.ink_pages(doc, clips, place, cs, ft, range.clone()) {
                // What shows can't be told: no link rather than a guessed one.
                Ink::Unknown => return None,
                Ink::Undrawn => undrawn = true,
                Ink::Pages(pages) => hits.extend(pages),
            }
        }
        if undrawn {
            return Some(frame.local);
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

    fn ink_pages<'b>(
        &self,
        doc: &Document,
        clips: &mut AncestorClips<'b>,
        place: &'b FramePage,
        cs: &ComposedStory,
        ft: &FrameText,
        range: Range<usize>,
    ) -> Ink {
        let loc = &place.loc;
        let SpreadRef::Doc(si) = loc.spread else { return Ink::Undrawn };
        if place.widget || !shown_with(doc, loc, true) {
            return Ink::Undrawn;
        }
        let Some(item) = doc.item_at(loc) else { return Ink::Undrawn };
        let Some(text_frame) = item.text_frame() else { return Ink::Undrawn };
        let xf = place.xf;
        if !xf.is_finite() || xf.determinant().abs() <= 1e-12 {
            return Ink::Undrawn;
        }
        let mut views = Vec::new();
        for (i, page) in doc.spreads[si].pages.iter().enumerate() {
            let abs = place.first + i;
            let trim = page.bounds();
            let clip = self.index.sheet_of_page(abs).map_or(trim, |s| self.sheets[s].shown());
            let Some(area) = clips.visible_area(doc, loc, abs, trim, clip) else { return Ink::Unknown };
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
        if let Some(pt) = &text_frame.options.path {
            // Path lettering is not clipped to the path. Keep glyph positions
            // intact and let the painter place just this paragraph's outlines.
            let path = designcraft_geom::corners::apply(&item.path, &item.corners);
            let mut heading = ft.clone();
            heading.lines.retain(|l| l.range.start < range.end && range.start < l.range.end);
            for line in &mut heading.lines {
                line.glyphs.retain(|g| range.contains(&g.byte));
            }
            for (style, outline) in designcraft_compose::path_glyphs(cs, &heading, &path, pt) {
                let Some(style) = cs.styles.get(style as usize) else { return Ink::Undrawn };
                if let Some((_, outline)) = crate::text::path_ink(style, outline) {
                    include(xf * outline);
                }
            }
        } else if ft.lines.iter().filter(|l| l.range.start < range.end && range.start < l.range.end).any(|l| outside_stroke_only_line(cs, l, &range))
        {
            // The painter cuts the stroke to outside the letters, which `heading_ink` does not.
            return Ink::Unknown;
        } else {
            let text = xf * doc.text_local(item);
            crate::text::heading_ink(cs, ft, range, |outline| include(text * outline));
        }
        Ink::Pages(hits)
    }
}

/// Where a heading's letters in one frame show.
enum Ink {
    /// The geometry does not tell.
    Unknown,
    /// The PDF does not draw the frame.
    Undrawn,
    Pages(Vec<usize>),
}

/// Whether any letter of `line` in `range` is drawn as a stroke outside it only.
pub(super) fn outside_stroke_only_line(cs: &ComposedStory, line: &designcraft_compose::Line, range: &Range<usize>) -> bool {
    line.glyphs.iter().any(|g| g.visible && range.contains(&g.byte) && cs.styles.get(g.style as usize).is_some_and(crate::text::outside_stroke_only))
}

fn walk(it: &designcraft_doc::Item, parent: Affine, loc: &mut ItemLoc, record: &mut impl FnMut(&designcraft_doc::Item, Affine, &ItemLoc)) {
    record(it, parent, loc);
    for (i, child) in it.children().iter().enumerate() {
        loc.path.push(i);
        walk(child, parent * it.xf, loc, record);
        loc.path.pop();
    }
}

// The absolute page fixes the spread, trim and bleed. A path prefix identifies
// a placement on that spread, even when two placements share an item ID.
#[derive(Default)]
pub(super) struct AncestorClips<'a> {
    by_page: HashMap<(usize, &'a [usize]), Option<Visibility>>,
    #[cfg(test)]
    ancestor_checks: usize,
}

#[derive(Clone, Copy)]
enum Visibility {
    Culled,
    Visible(Rect),
}

impl<'a> AncestorClips<'a> {
    fn visible_area(&mut self, doc: &Document, loc: &'a ItemLoc, abs: usize, mut area: Rect, clip: Rect) -> Option<Rect> {
        let (&top, rest) = loc.path.split_first()?;
        let mut it = doc.spread(loc.spread)?.items.get(top)?.as_ref();
        let mut parent = Affine::IDENTITY;
        for (depth, &child) in rest.iter().enumerate() {
            // Group bounds walk the entire subtree. Share that work across
            // siblings, including when the page culls the whole group.
            let visibility = *self.by_page.entry((abs, &loc.path[..=depth])).or_insert_with(|| {
                #[cfg(test)]
                {
                    self.ancestor_checks += 1;
                }
                visibility(it, parent, area, clip)
            });
            match visibility? {
                Visibility::Culled => return Some(Rect::ZERO),
                Visibility::Visible(rect) => area = rect,
            }
            parent *= it.xf;
            it = it.children().get(child)?;
        }
        match visibility(it, parent, area, clip)? {
            Visibility::Culled => Some(Rect::ZERO),
            Visibility::Visible(rect) => Some(rect),
        }
    }
}

/// How the frames around an item cut it off: a frame with pasted-in items clips them.
#[derive(Clone, Copy)]
pub(super) enum Clip {
    Open,
    /// Nothing outside this rectangle shows.
    Rect(Rect),
    /// A clip that is not a rectangle: its bounds do not tell what shows.
    Unresolved,
}

/// The clip of the frames around the item at `loc`.
pub(super) fn enclosing_clip(doc: &Document, loc: &ItemLoc) -> Clip {
    let mut clip = Clip::Open;
    let Some((&top, rest)) = loc.path.split_first() else { return clip };
    let Some(mut it) = doc.spread(loc.spread).and_then(|sp| sp.items.get(top)).map(|it| it.as_ref()) else { return clip };
    let mut parent = Affine::IDENTITY;
    for &child in rest {
        if it.has_nested_items() {
            let Some(bounds) = rect_clip(it, parent) else { return Clip::Unresolved };
            clip = Clip::Rect(match clip {
                Clip::Rect(c) => c.intersect(bounds),
                _ => bounds,
            });
        }
        parent *= it.xf;
        let Some(next) = it.children().get(child) else { break };
        it = next;
    }
    clip
}

/// The frame `it` under `parent` as a clip, if it is a rectangle with level sides.
fn rect_clip(it: &designcraft_doc::Item, parent: Affine) -> Option<Rect> {
    let path = parent * it.xf * designcraft_geom::corners::apply(&it.path, &it.corners);
    let bounds = path.bounding_box();
    // The contour sum and width times height round differently for fractional coordinates.
    let area_error = (path.area().abs() - bounds.area()).abs();
    (path.segments().count() == 4 && area_error.is_finite() && area_error <= 1e-9 * bounds.area()).then_some(bounds)
}

/// Apply the painter's sheet culling at every level. A pasted-into frame
/// clips its children, a group does not. Leave unfamiliar clips unresolved.
fn visibility(it: &designcraft_doc::Item, parent: Affine, mut area: Rect, clip: Rect) -> Option<Visibility> {
    if it.opacity <= 0. || !reaches(it, parent, clip) {
        return Some(Visibility::Culled);
    }
    if it.has_nested_items() {
        area = area.intersect(rect_clip(it, parent)?);
    }
    Some(Visibility::Visible(area))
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

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_doc::{Content, Item, Shape, build::NewDocument};
    use designcraft_geom::{path::PathData, shapes};
    use std::sync::Arc;

    #[test]
    fn siblings_check_the_group_once_per_page() {
        let mut doc = Document::new(&NewDocument::default());
        let spread = SpreadRef::Doc(0);
        let layer = doc.default_layer();
        let mut group = Item::new(ItemId(1), layer, Shape::Group, PathData::default());
        group.xf = Affine::translate((3., 1.));
        let paths: Vec<_> = (0..160).map(|i| ItemLoc { spread, path: vec![0, i] }).collect();
        let items = (0..paths.len())
            .map(|i| {
                let y = i as f64 * 2.;
                Arc::new(Item::new(ItemId(i as u64 + 2), layer, Shape::Rectangle, shapes::rectangle(Rect::new(0., y, 10., y + 1.))))
            })
            .collect();
        group.content = Content::Group { items };
        doc.insert_item(spread, group, None).unwrap();

        let pages = [Rect::new(0., 0., 400., 400.), Rect::new(400., 0., 800., 400.)];
        let mut clips = AncestorClips::default();
        for path in &paths {
            for (page, trim) in pages.into_iter().enumerate() {
                let area = clips.visible_area(&doc, path, page, trim, trim).unwrap();
                assert_eq!(area, if page == 0 { trim } else { Rect::ZERO });
            }
        }
        assert_eq!(clips.ancestor_checks, pages.len());
    }
}
