use super::page_decor::dashed;
use super::render::c32;
use super::rulers::hair;
use super::text_overlay::{draw_text_selection, forget_hidden_cell};
use super::{
    Affine, CanvasLayout, Color32, Content, DRect, DesignApp, Document, Item, Point, Pos2, Rect, Selection, Stroke, StrokeKind, Xf, compose, in_view,
    pos2, vec2,
};

/// Spread-space → canvas transform for an item at `loc`.
pub(crate) fn item_canvas_xf(doc: &Document, layout: &CanvasLayout, id: designcraft_doc::ItemId) -> Option<(Affine, &'static str)> {
    let loc = doc.find(id)?;
    // Items on spreads that aren't laid out (document pages while parents are being edited, or
    // the reverse) have no place on the canvas.
    let slot = layout.slot(loc.spread)?;
    Some((slot.xf * doc.parent_xf(&loc), ""))
}

pub(super) fn path_screen(it: &Item, xf: &Xf, a: Affine) -> Vec<Vec<Pos2>> {
    let bp = it.path.to_bezpath();
    let full = a * it.xf;
    let mut out = Vec::new();
    let mut cur: Vec<Pos2> = Vec::new();
    designcraft_geom::kurbo::flatten(&bp, 0.25 / xf.zoom.max(0.01), |el| {
        use designcraft_geom::PathEl::*;
        match el {
            MoveTo(p) => {
                if cur.len() > 1 {
                    out.push(std::mem::take(&mut cur));
                }
                cur.clear();
                cur.push(xf.to_screen(full * p));
            }
            LineTo(p) => cur.push(xf.to_screen(full * p)),
            ClosePath => {
                if let Some(f) = cur.first().copied() {
                    cur.push(f);
                }
            }
            _ => {}
        }
    });
    if cur.len() > 1 {
        out.push(cur);
    }
    out
}

/// Frame edges (Show/Hide Frame Edges): the items' outlines, parent items' dashed.
pub(super) fn draw_frames(app: &DesignApp, painter: &egui::Painter, xf: &Xf, doc: &Document, layout: &CanvasLayout) {
    if !app.ui.frame_edges {
        return;
    }
    let ported = ported_frames(app, doc);
    // Only the objects that reach into the view are drawn, and only their stories are looked up:
    // an object out of view adds no shapes and no work on its story.
    let clip = painter.clip_rect();
    let parent_items = doc.parents.iter().any(|p| !p.items.is_empty());
    let active_doc = app.session.active().filter(|st| std::ptr::eq(doc, std::sync::Arc::as_ptr(&st.doc)));
    let table_hint_cache_id = active_doc.map(|_| egui::Id::unique(("table_hints", app.pane)));
    let (mut table_hint_cache, save_table_hints) = if let (Some(st), Some(cache_id)) = (active_doc, table_hint_cache_id) {
        let cached = painter.ctx().data(|d| d.get_temp::<TableHintCache>(cache_id));
        if let Some(c) = cached
            && c.uid == st.uid
            && c.doc.upgrade().is_some_and(|d| std::sync::Arc::ptr_eq(&d, &st.doc))
        {
            (c, false)
        } else {
            (TableHintCache { doc: std::sync::Arc::downgrade(&st.doc), uid: st.uid, hints: TableHintMap::default() }, true)
        }
    } else {
        (TableHintCache::default(), false)
    };
    let start_table_hints_len = table_hint_cache.hints.len();
    let (mut next_spread, mut next_page) = (0usize, 0usize);
    for slot in &layout.slots {
        let Some(sp) = doc.spread(slot.spread) else { continue };
        let slot_clip = xf.rect(slot.pasteboard).intersect(clip);
        if !slot_clip.is_positive() {
            continue;
        }
        let painter = painter.with_clip_rect(slot_clip);
        let a = slot.xf;
        let mut grid_canvas = GridlineCanvas {
            painter: &painter,
            xf,
            doc,
            cache: &app.session.cache,
            spread_bounds: slot.bounds,
            hints: &mut table_hint_cache.hints,
            clips: Vec::new(),
        };
        // Parent items on document pages, and base parents' items on a parent spread: dotted edges.
        if parent_items {
            let first_page = match slot.spread {
                designcraft_doc::SpreadRef::Doc(si) => {
                    if si < next_spread {
                        next_spread = 0;
                        next_page = 0;
                    }
                    while next_spread < si {
                        next_page += doc.spreads.get(next_spread).map_or(0, |s| s.pages.len());
                        next_spread += 1;
                    }
                    Some(next_page)
                }
                designcraft_doc::SpreadRef::Parent(_) => None,
            };
            for pi in 0..sp.pages.len() {
                let shown_on = match (slot.spread, first_page) {
                    (designcraft_doc::SpreadRef::Parent(p), _) => compose::ShownOn::Parent(p),
                    (_, Some(first)) => compose::ShownOn::Page(first + pi),
                    (_, None) => compose::ShownOn::Own,
                };
                for shown in doc.shown_parent_items(slot.spread, pi) {
                    let it = shown.item;
                    let shifted = a * Affine::translate((shown.dx, 0.0));
                    if in_view(xf, slot_clip, shifted.transform_rect_bbox(it.bounds()), EDGE_MARGIN) {
                        let col = doc.layer(it.layer).map(|l| c32(l.color)).unwrap_or(Color32::LIGHT_BLUE);
                        for poly in path_screen(it, xf, shifted) {
                            for w in poly.windows(2) {
                                dashed(&painter, w[0], w[1], Stroke::new(hair(&painter), col.gamma_multiply(0.8)), 2.0, 2.0);
                            }
                        }
                    }
                    draw_item_table_gridlines(&mut grid_canvas, it, shifted, shown_on, 0);
                }
            }
        }
        let seen: Vec<&std::sync::Arc<Item>> =
            sp.items.iter().filter(|it| reach(it, 0).is_none_or(|r| in_view(xf, slot_clip, a.transform_rect_bbox(r), EDGE_MARGIN))).collect();
        for it in &seen {
            draw_item_edges(&painter, xf, doc, &app.session.cache, it, a);
        }
        for it in &sp.items {
            draw_item_table_gridlines(&mut grid_canvas, it, a, compose::ShownOn::Own, 0);
        }
        // Every overset frame, selected or not and inside groups too, shows its red mark at the
        // out port (InDesign shows it only on the selected frame; a report in Preflight is easy
        // to miss while laying out).
        for (it, c) in seen.iter().flat_map(|it| overset_marks(app, doc, layout, std::slice::from_ref(*it), xf.zoom, &ported)) {
            let c = xf.to_screen(c);
            let s = designcraft_tools::thread::PORT_SIZE_PX as f32;
            painter.rect_filled(Rect::from_center_size(c, vec2(s, s)), 0.0, super::marks::HANDLE_FILL);
            painter.rect_stroke(Rect::from_center_size(c, vec2(s, s)), 0.0, Stroke::new(hair(&painter), layer_color(doc, it)), StrokeKind::Inside);
            let red = super::marks::OVERSET;
            painter.line_segment([c - vec2(2.5, 0.0), c + vec2(2.5, 0.0)], Stroke::new(1.5, red));
            painter.line_segment([c - vec2(0.0, 2.5), c + vec2(0.0, 2.5)], Stroke::new(1.5, red));
        }
        draw_overset_cells(app, &painter, xf, doc, layout, &seen);
        // Tagged frames in their tag's colour.
        if app.ui.tagged_frames {
            for top in &sp.items {
                top.walk(&mut |it: &Item| {
                    if it.xml_tag.is_empty() || !in_view(xf, slot_clip, (a * it.xf).transform_rect_bbox(it.inner_bounds()), EDGE_MARGIN) {
                        return;
                    }
                    let Some(t) = doc.xml.tags.iter().find(|t| t.name == it.xml_tag) else { return };
                    let col = Color32::from_rgb(t.color[0], t.color[1], t.color[2]);
                    for poly in path_screen(it, xf, a) {
                        for w in poly.windows(2) {
                            painter.line_segment([w[0], w[1]], Stroke::new(2.5, col));
                        }
                    }
                });
            }
        }
    }
    if let Some(cache_id) = table_hint_cache_id
        && (save_table_hints || table_hint_cache.hints.len() != start_table_hints_len)
    {
        painter.ctx().data_mut(|d| d.insert_temp(cache_id, table_hint_cache));
    }
}

/// A red dot inside the bottom-right corner of every table cell whose contents don't fit, in the
/// visible text frames among `items` (groups walked), repeated header and footer copies and the
/// cells of tables nested in cells included.
fn draw_overset_cells(app: &DesignApp, painter: &egui::Painter, xf: &Xf, doc: &Document, layout: &CanvasLayout, items: &[&std::sync::Arc<Item>]) {
    let mut frames = Vec::new();
    for it in items {
        visible_text_frames(doc, it, 0, &mut frames);
    }
    for (it, sid) in frames {
        let cs = app.session.cache.get(doc, sid, None);
        let Some(ft) = cs.frame(it.id) else { continue };
        if !any_overset_cell(ft) {
            continue;
        }
        let Some((a, _)) = item_canvas_xf(doc, layout, it.id) else { continue };
        overset_cell_dots(painter, xf, ft, a * doc.text_xf(it));
    }
}

/// The text frames in `it` and the groups in it, leaving out hidden ones and those on hidden
/// layers, a hidden group with all it holds.
fn visible_text_frames<'a>(doc: &Document, it: &'a Item, depth: usize, out: &mut Vec<(&'a Item, designcraft_doc::StoryId)>) {
    if it.hidden || doc.layer(it.layer).is_some_and(|l| !l.visible) {
        return;
    }
    match &it.content {
        Content::Text(tf) => out.push((it, tf.story)),
        Content::Group { items } if depth < PORT_GROUP_DEPTH => {
            for child in items {
                visible_text_frames(doc, child, depth + 1, out);
            }
        }
        _ => {}
    }
}

/// Whether a table cell in `ft`, or in a table nested in one of its cells, is overset.
fn any_overset_cell(ft: &compose::FrameText) -> bool {
    ft.tables.iter().flat_map(|t| &t.cells).any(|c| c.overset || c.text.frames.first().is_some_and(any_overset_cell))
}

/// The overset dots of `ft`'s table cells and of the tables nested in them, each nested table's
/// clipped to its container cell as the renderer clips the table; `m` maps `ft`'s text space to
/// the canvas.
fn overset_cell_dots(painter: &egui::Painter, xf: &Xf, ft: &compose::FrameText, m: Affine) {
    for c in ft.tables.iter().flat_map(|t| &t.cells) {
        if c.overset {
            let (centre, radius) = overset_dot(xf, m, c.rect);
            painter.circle_filled(centre, radius, super::marks::OVERSET);
        }
        if let Some(nested) = c.text.frames.first() {
            let inside = super::text_overlay::clipped(painter, xf, m, Some(c.rect));
            overset_cell_dots(&inside, xf, nested, m * c.text_xf());
        }
    }
}

/// The overset dot of cell rectangle `r`, drawn through `m` and the view, rotated or not: its centre 5 screen
/// points in from both edges at the bottom-right corner, and a radius of 2.5. In a cell less than 10 points
/// across on screen the centre sits at the middle of that side and the radius shrinks to fit, down to 1 so
/// the dot still shows.
fn overset_dot(xf: &Xf, m: Affine, r: DRect) -> (Pos2, f32) {
    let at = |x: f64, y: f64| xf.to_screen(m * Point::new(x, y));
    let corner = at(r.x1, r.y1);
    let (along, up) = (at(r.x0, r.y1) - corner, at(r.x1, r.y0) - corner);
    let inset = |side: egui::Vec2| side.normalized() * (side.length() / 2.0).min(5.0);
    let radius = (along.length().min(up.length()) / 2.0).clamp(1.0, 2.5);
    (corner + inset(along) + inset(up), radius)
}

/// How far, in screen points, an object's edges and port marks paint past its bounds: the 8.5 pt
/// port square is centred on the frame's edge.
const EDGE_MARGIN: f32 = 8.0;

/// A rectangle around `it` and everything nested in it, in its parent's space: every anchor and
/// handle of its path, and those of the objects grouped or pasted into it, which can lie outside
/// its own outline. None when the nesting is deeper than [`PORT_GROUP_DEPTH`].
fn reach(it: &Item, depth: usize) -> Option<DRect> {
    if depth > PORT_GROUP_DEPTH {
        return None;
    }
    let mut all: Option<DRect> = None;
    let mut add = |r: DRect| all = Some(all.map_or(r, |a| a.union(r)));
    for p in it.path.subpaths.iter().flat_map(|sp| &sp.anchors).flat_map(|a| [a.p, a.h_in, a.h_out]) {
        add(DRect::from_points(p, p));
    }
    for c in it.children() {
        add(reach(c, depth + 1)?);
    }
    Some(it.xf.transform_rect_bbox(all.unwrap_or(DRect::ZERO)))
}

fn draw_item_edges(painter: &egui::Painter, xf: &Xf, doc: &Document, cache: &compose::Cache, it: &Item, a: Affine) {
    if it.hidden || doc.layer(it.layer).is_some_and(|l| !l.visible) {
        return;
    }
    let col = doc.layer(it.layer).map(|l| c32(l.color)).unwrap_or(Color32::LIGHT_BLUE);
    // A group shows its children's edges. A frame with items pasted into it shows only its own:
    // they are clipped to it, and their edges would run out past it (#2345).
    if let Content::Group { items } = &it.content
        && it.is_group()
    {
        for c in items {
            draw_item_edges(painter, xf, doc, cache, c, a * it.xf);
        }
        return;
    }
    // Frames without a stroke show their edge, as do frames holding content; other shapes with
    // strokes are visible already.
    let show = it.stroke.is_none() || it.has_nested_items() || matches!(it.content, Content::Text(_) | Content::Graphic(_));
    if show {
        for poly in path_screen(it, xf, a) {
            painter.add(egui::Shape::line(poly, Stroke::new(hair(painter), col.gamma_multiply(0.75))));
        }
    }
    // A text frame's column guides and inset box, paler than its edge, on every frame (#2398).
    let guides = column_guides(doc, cache, it);
    if !guides.is_empty() {
        let m = a * doc.text_xf(it);
        let stroke = Stroke::new(hair(painter), col.gamma_multiply(0.4));
        for (p0, p1) in guides {
            painter.line_segment([xf.to_screen(m * p0), xf.to_screen(m * p1)], stroke);
        }
    }
    // Empty graphic frame: the X.
    if it.is_empty_graphic_frame() {
        let m = a * it.xf;
        for (p0, p1) in frame_x(it) {
            painter.line_segment([xf.to_screen(m * p0), xf.to_screen(m * p1)], Stroke::new(hair(painter), col.gamma_multiply(0.75)));
        }
    }
}

/// The column guides of a text frame, in its text space, where its composed text places the
/// columns: for each gutter, the right edge of the column before it and the left edge of the column
/// after it, over the columns' height; and, when the frame has an inset, the box its text is set
/// in, as InDesign shows them (#2398). None for one column and no inset, text on a path, a frame
/// the story doesn't reach, or the inset box of a frame that isn't a rectangle (only its top inset
/// applies there).
pub(super) fn column_guides(doc: &Document, cache: &compose::Cache, it: &Item) -> Vec<(Point, Point)> {
    let Some(tf) = it.text_frame().filter(|tf| tf.options.path.is_none()) else { return vec![] };
    let inset = it.shape == designcraft_doc::Shape::Rectangle && tf.options.inset.iter().any(|v| v.is_finite() && *v > 0.0);
    if tf.options.columns <= 1 && !inset {
        return vec![];
    }
    let cs = cache.get(doc, tf.story, None);
    let Some(ft) = cs.frame(it.id) else { return vec![] };
    // Right-to-left stories list their columns from the right: go by position.
    let mut cols = ft.columns.clone();
    cols.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    let mut out = Vec::new();
    for pair in cols.windows(2) {
        if let [l, r] = pair {
            out.push((Point::new(l.x1, l.y0), Point::new(l.x1, l.y1)));
            out.push((Point::new(r.x0, r.y0), Point::new(r.x0, r.y1)));
        }
    }
    if inset && let Some(first) = cols.first() {
        let area = cols.iter().fold(*first, |acc, c| acc.union(*c));
        let [p0, p1, p2, p3] = [(area.x0, area.y0), (area.x1, area.y0), (area.x1, area.y1), (area.x0, area.y1)].map(|(x, y)| Point::new(x, y));
        out.extend([(p0, p1), (p1, p2), (p2, p3), (p3, p0)]);
    }
    out
}

const MAX_TABLE_GRIDLINE_DEPTH: usize = 16;

fn max_pad(a: f64, b: f64) -> f64 {
    if a.is_finite() && b.is_finite() { a.max(b) } else { f64::INFINITY }
}

fn add_pad(a: f64, b: f64) -> f64 {
    if a.is_finite() && b.is_finite() { a + b } else { f64::INFINITY }
}

#[derive(Clone, Copy, Default)]
struct TableHint {
    any: bool,
    max_x: f64,
    max_y: f64,
    anchored_overflow: bool,
}

impl TableHint {
    fn merge(&mut self, other: Self) {
        self.any |= other.any;
        self.max_x = max_pad(self.max_x, other.max_x);
        self.max_y = max_pad(self.max_y, other.max_y);
        self.anchored_overflow |= other.anchored_overflow;
    }
}

type TableHintMap = std::sync::Arc<std::collections::HashMap<designcraft_doc::StoryId, TableHint>>;

#[derive(Clone, Default)]
struct TableHintCache {
    doc: std::sync::Weak<Document>,
    uid: u64,
    hints: TableHintMap,
}

#[cfg(test)]
pub(super) fn table_hint_cache_ptr(ctx: &egui::Context, pane: u8) -> Option<usize> {
    ctx.data(|d| d.get_temp::<TableHintCache>(egui::Id::unique(("table_hints", pane))).map(|c| std::sync::Arc::as_ptr(&c.hints) as usize))
}

fn anchor_pad(pos: &designcraft_doc::AnchorPosition, b: DRect) -> f64 {
    let base = b.width().max(b.height()).max(0.0);
    let extra = match pos {
        designcraft_doc::AnchorPosition::Inline { y_offset } => y_offset.abs(),
        designcraft_doc::AnchorPosition::AboveLine { space_before, space_after, .. } => space_before.abs() + space_after.abs(),
        designcraft_doc::AnchorPosition::Custom { x_offset, y_offset, .. } => x_offset.abs() + y_offset.abs(),
    };
    base + extra
}

fn item_table_hint(doc: &Document, it: &Item, depth: usize, seen_stories: &mut Vec<designcraft_doc::StoryId>) -> TableHint {
    if depth > MAX_TABLE_GRIDLINE_DEPTH || it.hidden || doc.layer(it.layer).is_some_and(|l| !l.visible) {
        return TableHint::default();
    }
    if it.is_group() {
        let mut hint = TableHint::default();
        for c in it.shown_children() {
            hint.merge(item_table_hint(doc, c, depth + 1, seen_stories));
        }
        return hint;
    }
    if it.has_nested_items() {
        let mut hint = TableHint::default();
        for c in it.children() {
            hint.merge(item_table_hint(doc, c, depth + 1, seen_stories));
        }
        return hint;
    }
    let Some(tf) = it.text_frame().filter(|tf| tf.options.path.is_none()) else {
        return TableHint::default();
    };
    if seen_stories.contains(&tf.story) {
        return TableHint::default();
    }
    let Some(story) = doc.story(tf.story) else {
        return TableHint::default();
    };
    if story.tables.is_empty() && story.notes.is_empty() && story.objects.is_empty() {
        return TableHint::default();
    }
    seen_stories.push(tf.story);
    let hint = story_table_hint_inner(doc, story, depth + 1, seen_stories);
    seen_stories.pop();
    hint
}

fn story_table_hint_inner(
    doc: &Document,
    story: &designcraft_doc::Story,
    depth: usize,
    seen_stories: &mut Vec<designcraft_doc::StoryId>,
) -> TableHint {
    if depth > MAX_TABLE_GRIDLINE_DEPTH {
        return TableHint::default();
    }
    let mut hint = TableHint::default();
    let mut max_w = 0.0f64;
    let mut total_neg_y = 0.0f64;
    let mut max_cell_y = 0.0f64;
    for t in story.tables.values() {
        hint.any = true;
        let w: f64 = t.columns.iter().map(|c| c.width).filter(|w| w.is_finite() && *w > 0.0).sum();
        max_w = max_pad(max_w, w);
        let neg_before = if t.options.space_before.is_finite() { (-t.options.space_before).max(0.0) } else { f64::INFINITY };
        let neg_after = if t.options.space_after.is_finite() { (-t.options.space_after).max(0.0) } else { f64::INFINITY };
        total_neg_y = add_pad(total_neg_y, add_pad(neg_before, neg_after));
        for c in &t.cells {
            let sub = story_table_hint_inner(doc, &c.text, depth + 1, seen_stories);
            hint.any |= sub.any;
            hint.anchored_overflow |= sub.anchored_overflow;
            // A nested table starts inside its cell, at most the outer table's width from the frame edge.
            max_w = max_pad(max_w, add_pad(w, sub.max_x));
            max_cell_y = max_pad(max_cell_y, sub.max_y);
        }
    }
    let mut max_indent = 0.0f64;
    let mut neg_para_after = 0.0f64;
    let mut any_aligned = false;
    if !story.tables.is_empty() {
        for (i, pf) in story.paras.iter().enumerate() {
            if pf.table.is_none() {
                continue;
            }
            let (pp, _) = doc.styles.resolve_para(pf);
            any_aligned |= matches!(
                pp.align,
                designcraft_doc::Align::Center
                    | designcraft_doc::Align::CenterJustified
                    | designcraft_doc::Align::Right
                    | designcraft_doc::Align::RightJustified
            );
            let indent = pp.left_indent.abs().max(pp.right_indent.abs());
            max_indent = max_pad(max_indent, indent);
            if let Some(prev) = i.checked_sub(1).and_then(|pi| story.paras.get(pi)) {
                let (prev_pp, _) = doc.styles.resolve_para(prev);
                let neg = if prev_pp.space_after.is_finite() { (-prev_pp.space_after).max(0.0) } else { f64::INFINITY };
                neg_para_after = max_pad(neg_para_after, neg);
            }
        }
        if any_aligned && story.frames.len() > 1 {
            let max_measure = story
                .frames
                .iter()
                .filter_map(|fid| doc.item(*fid).or_else(|| doc.anchored_item(*fid)))
                .map(|it| {
                    let b = it.inner_bounds();
                    if story.vertical { b.height() } else { b.width() }
                })
                .filter(|m| m.is_finite() && *m > 0.0)
                .fold(0.0f64, f64::max);
            max_w = max_pad(max_w, max_measure);
        }
        hint.max_x = max_pad(hint.max_x, add_pad(max_w, max_indent));
        hint.max_y = max_pad(hint.max_y, add_pad(add_pad(total_neg_y, neg_para_after), max_cell_y));
    }
    for n in &story.notes {
        hint.merge(story_table_hint_inner(doc, &n.text, depth + 1, seen_stories));
    }
    for o in &story.objects {
        let sub = item_table_hint(doc, &o.item, depth + 1, seen_stories);
        if sub.any {
            hint.any = true;
            hint.anchored_overflow = true;
            let apad = anchor_pad(&o.position, o.item.bounds());
            hint.max_x = max_pad(hint.max_x, add_pad(apad, sub.max_x));
            hint.max_y = max_pad(hint.max_y, add_pad(apad, sub.max_y));
        }
    }
    hint
}

fn story_table_hint_cached(doc: &Document, sid: designcraft_doc::StoryId, story: &designcraft_doc::Story, hints: &mut TableHintMap) -> TableHint {
    if story.tables.is_empty() && story.notes.is_empty() && story.objects.is_empty() {
        return TableHint::default();
    }
    if let Some(&cached) = hints.get(&sid) {
        return cached;
    }
    let mut seen = vec![sid];
    let hint = story_table_hint_inner(doc, story, 0, &mut seen);
    std::sync::Arc::make_mut(hints).insert(sid, hint);
    hint
}

fn item_has_tables_cached(doc: &Document, it: &Item, hints: &mut TableHintMap, depth: usize) -> bool {
    if depth > PORT_GROUP_DEPTH || it.hidden || doc.layer(it.layer).is_some_and(|l| !l.visible) {
        return false;
    }
    if it.is_group() {
        return it.shown_children().any(|c| item_has_tables_cached(doc, c, hints, depth + 1));
    }
    if it.has_nested_items() {
        return it.children().iter().any(|c| item_has_tables_cached(doc, c, hints, depth + 1));
    }
    let Some(tf) = it.text_frame().filter(|tf| tf.options.path.is_none()) else {
        return false;
    };
    doc.story(tf.story).is_some_and(|s| story_table_hint_cached(doc, tf.story, s, hints).any)
}

#[derive(Clone)]
struct ClipPoly {
    bbox: DRect,
    edges: Vec<(Point, Point)>,
}

fn clip_poly(it: &Item, clip_xf: Affine, zoom: f64) -> Option<ClipPoly> {
    let mut bp = if it.corners.is_none() { it.path.to_bezpath() } else { designcraft_geom::corners::apply(&it.path, &it.corners) };
    bp.apply_affine(clip_xf);
    let mut edges = Vec::new();
    let mut start: Option<Point> = None;
    let mut cur: Option<Point> = None;
    let mut bbox: Option<DRect> = None;
    let mut push_edge = |a: Point, b: Point| {
        if a.x.is_finite() && a.y.is_finite() && b.x.is_finite() && b.y.is_finite() && a != b {
            edges.push((a, b));
            let r = DRect::from_points(a, b);
            bbox = Some(bbox.map_or(r, |acc| acc.union(r)));
        }
    };
    designcraft_geom::kurbo::flatten(&bp, 0.25 / zoom.max(0.01), |el| {
        use designcraft_geom::PathEl::*;
        match el {
            MoveTo(p) => {
                if let (Some(c), Some(s)) = (cur, start) {
                    push_edge(c, s);
                }
                start = Some(p);
                cur = Some(p);
            }
            LineTo(p) => {
                if let Some(c) = cur {
                    push_edge(c, p);
                }
                cur = Some(p);
            }
            ClosePath => {
                if let (Some(c), Some(s)) = (cur, start) {
                    push_edge(c, s);
                }
                cur = start;
            }
            _ => {}
        }
    });
    if let (Some(c), Some(s)) = (cur, start) {
        push_edge(c, s);
    }
    Some(ClipPoly { bbox: bbox?, edges })
}

fn clip_segment_to_poly(poly: &ClipPoly, a: Point, b: Point, out: &mut Vec<(Point, Point)>) {
    if a.x.max(b.x) < poly.bbox.x0 - 1e-6
        || a.x.min(b.x) > poly.bbox.x1 + 1e-6
        || a.y.max(b.y) < poly.bbox.y0 - 1e-6
        || a.y.min(b.y) > poly.bbox.y1 + 1e-6
    {
        return;
    }
    let d = b - a;
    let len2 = d.hypot2();
    let len = len2.sqrt();
    if !len.is_finite() || len <= 0.0 {
        return;
    }
    let tol = 1e-6 * len;
    let mut w = 0i32;
    let mut events: Vec<(f64, i32)> = Vec::new();
    let mut kept: Vec<(f64, f64)> = Vec::new();
    for &(ea, eb) in &poly.edges {
        let s0 = d.x * (ea.y - a.y) - d.y * (ea.x - a.x);
        let s1 = d.x * (eb.y - a.y) - d.y * (eb.x - a.x);
        if s0.abs() <= tol && s1.abs() <= tol {
            let t0 = ((ea - a).dot(d) / len2).clamp(0.0, 1.0);
            let t1 = ((eb - a).dot(d) / len2).clamp(0.0, 1.0);
            if (t1 - t0).abs() > 1e-9 {
                kept.push((t0.min(t1), t0.max(t1)));
            }
        }
        let delta = if s0 <= 0.0 && s1 > 0.0 {
            1
        } else if s0 > 0.0 && s1 <= 0.0 {
            -1
        } else {
            continue;
        };
        let u = s0 / (s0 - s1);
        let p = ea + (eb - ea) * u;
        let t = (p - a).dot(d) / len2;
        if t <= 1e-9 {
            w += delta;
        } else if t < 1.0 - 1e-9 {
            events.push((t, delta));
        }
    }
    events.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut i = 0;
    let mut prev_t = 0.0;
    while i < events.len() {
        let t = events[i].0;
        let mut delta = 0;
        while i < events.len() && events[i].0 - t <= 1e-9 {
            delta += events[i].1;
            i += 1;
        }
        if w != 0 && t - prev_t > 1e-9 {
            kept.push((prev_t, t));
        }
        w += delta;
        prev_t = t;
    }
    if w != 0 && 1.0 - prev_t > 1e-9 {
        kept.push((prev_t, 1.0));
    }
    kept.sort_by(|x, y| x.0.total_cmp(&y.0).then_with(|| x.1.total_cmp(&y.1)));
    let mut run: Option<(f64, f64)> = None;
    for (s, e) in kept {
        match &mut run {
            Some((_, end)) if s <= *end + 1e-7 => *end = end.max(e),
            Some((rs, re)) => {
                out.push((a + d * *rs, a + d * *re));
                run = Some((s, e));
            }
            None => run = Some((s, e)),
        }
    }
    if let Some((rs, re)) = run {
        out.push((a + d * rs, a + d * re));
    }
}

fn clip_segment(clips: &[ClipPoly], a: Point, b: Point, mut emit: impl FnMut(Point, Point)) {
    if clips.is_empty() {
        emit(a, b);
        return;
    }
    let mut cur = vec![(a, b)];
    let mut next = Vec::new();
    for poly in clips {
        next.clear();
        for &(sa, sb) in &cur {
            clip_segment_to_poly(poly, sa, sb, &mut next);
        }
        std::mem::swap(&mut cur, &mut next);
        if cur.is_empty() {
            return;
        }
    }
    for (ca, cb) in cur {
        emit(ca, cb);
    }
}

struct GridlineCollector<'a, F> {
    doc: &'a Document,
    cache: &'a compose::Cache,
    hints: &'a mut TableHintMap,
    clips: Vec<ClipPoly>,
    zoom: f64,
    visiting: Vec<designcraft_doc::ItemId>,
    emit: F,
}

impl<F: FnMut(Color32, Point, Point)> GridlineCollector<'_, F> {
    fn emit_seg(col: Color32, clips: &[ClipPoly], emit: &mut F, a: Point, b: Point) {
        clip_segment(clips, a, b, |ca, cb| emit(col, ca, cb));
    }

    fn collect_frame(&mut self, ft: &compose::FrameText, frame_xf: Affine, col: Color32, depth: usize) {
        if depth > MAX_TABLE_GRIDLINE_DEPTH {
            return;
        }
        for t in &ft.tables {
            let has_fallback_stroke =
                t.strokes.iter().any(|s| !s.stroke.weight.is_finite() || self.doc.resolve_color(&s.stroke.color, s.stroke.tint).is_none());
            if has_fallback_stroke {
                let mut segs = t.gridlines.clone();
                let mut resolved = Vec::new();
                for s in &t.strokes {
                    if !s.stroke.weight.is_finite() || self.doc.resolve_color(&s.stroke.color, s.stroke.tint).is_none() {
                        segs.push((s.a, s.b));
                    } else {
                        resolved.push((s.a, s.b));
                    }
                }
                compose::coalesce_gridlines(&mut segs);
                if !resolved.is_empty() {
                    compose::subtract_gridline_spans(&mut segs, &resolved);
                }
                for (a, b) in segs {
                    Self::emit_seg(col, &self.clips, &mut self.emit, frame_xf * a, frame_xf * b);
                }
            } else {
                for &(a, b) in &t.gridlines {
                    Self::emit_seg(col, &self.clips, &mut self.emit, frame_xf * a, frame_xf * b);
                }
            }
            for c in t.cells.iter().filter(|c| c.graphic.is_none()) {
                if let Some(cft) = c.text.frames.first() {
                    self.collect_frame(cft, frame_xf * c.text_xf(), col, depth + 1);
                }
            }
        }
        for n in &ft.notes {
            if let Some(nft) = n.text.frames.first() {
                self.collect_frame(nft, frame_xf * Affine::translate(n.origin.to_vec2()), col, depth + 1);
            }
        }
        for o in &ft.objects {
            self.collect_anchored(&o.object.item, frame_xf * Affine::translate(o.origin.to_vec2()), depth + 1);
        }
    }

    fn collect_anchored(&mut self, it: &Item, parent_xf: Affine, depth: usize) {
        if depth > MAX_TABLE_GRIDLINE_DEPTH || it.hidden || self.doc.layer(it.layer).is_some_and(|l| !l.visible) || self.visiting.contains(&it.id) {
            return;
        }
        self.visiting.push(it.id);
        if it.is_group() {
            let next_xf = parent_xf * it.xf;
            for c in it.shown_children() {
                self.collect_anchored(c, next_xf, depth + 1);
            }
        } else if it.has_nested_items() {
            let next_xf = parent_xf * it.xf;
            if it.children().iter().any(|c| item_has_tables_cached(self.doc, c, self.hints, depth + 1))
                && let Some(poly) = clip_poly(it, next_xf, self.zoom)
            {
                self.clips.push(poly);
                for c in it.children() {
                    self.collect_anchored(c, next_xf, depth + 1);
                }
                self.clips.pop();
            }
        } else if let Some(tf) = it.text_frame().filter(|tf| tf.options.path.is_none())
            && self.doc.story(tf.story).is_some_and(|s| story_table_hint_cached(self.doc, tf.story, s, self.hints).any)
        {
            let cs = self.cache.get_on(self.doc, tf.story, compose::ShownOn::Own);
            if let Some(ft) = cs.frame(it.id) {
                self.collect_frame(ft, parent_xf * self.doc.text_xf(it), layer_color(self.doc, it), depth + 1);
            }
        }
        self.visiting.pop();
    }
}

struct GridlineCanvas<'a> {
    painter: &'a egui::Painter,
    xf: &'a Xf,
    doc: &'a Document,
    cache: &'a compose::Cache,
    spread_bounds: DRect,
    hints: &'a mut TableHintMap,
    clips: Vec<ClipPoly>,
}

fn draw_item_table_gridlines(g: &mut GridlineCanvas<'_>, it: &Item, a: Affine, shown_on: compose::ShownOn, depth: usize) {
    if depth > PORT_GROUP_DEPTH || it.hidden || g.doc.layer(it.layer).is_some_and(|l| !l.visible) {
        return;
    }
    if it.is_group() {
        let next_xf = a * it.xf;
        for c in it.shown_children() {
            draw_item_table_gridlines(g, c, next_xf, shown_on, depth + 1);
        }
        return;
    }
    if it.has_nested_items() {
        let next_xf = a * it.xf;
        if !in_view(g.xf, g.painter.clip_rect(), next_xf.transform_rect_bbox(it.inner_bounds()), EDGE_MARGIN)
            || !it.children().iter().any(|c| item_has_tables_cached(g.doc, c, g.hints, depth + 1))
        {
            return;
        }
        let Some(poly) = clip_poly(it, next_xf, g.xf.zoom) else {
            return;
        };
        g.clips.push(poly);
        for c in it.children() {
            draw_item_table_gridlines(g, c, next_xf, shown_on, depth + 1);
        }
        g.clips.pop();
        return;
    }
    let Some(tf) = it.text_frame().filter(|tf| tf.options.path.is_none()) else {
        return;
    };
    let Some(story) = g.doc.story(tf.story) else {
        return;
    };
    let hint = story_table_hint_cached(g.doc, tf.story, story, g.hints);
    if !hint.any {
        return;
    }
    let inner = it.inner_bounds();
    let base = 36.0 + 0.25 * inner.width().max(inner.height()).max(0.0);
    let pad_x = max_pad(hint.max_x, base);
    let pad_y = max_pad(hint.max_y, base);
    let clip = g.painter.clip_rect();
    let frame_in_view = if pad_x.is_finite() && pad_y.is_finite() {
        let expanded = if hint.anchored_overflow {
            let pad = pad_x.max(pad_y);
            inner.inflate(pad, pad)
        } else if g.doc.frame_vertical(it) {
            inner.inflate(pad_y, pad_x)
        } else {
            inner.inflate(pad_x, pad_y)
        };
        in_view(g.xf, clip, (a * it.xf).transform_rect_bbox(expanded), EDGE_MARGIN)
    } else {
        true
    };
    if !frame_in_view && !(hint.anchored_overflow && in_view(g.xf, clip, g.spread_bounds, EDGE_MARGIN)) {
        return;
    }
    let cs = g.cache.get_on(g.doc, tf.story, shown_on);
    let Some(ft) = cs.frame(it.id) else {
        return;
    };
    let (painter, xf, doc, cache) = (g.painter, g.xf, g.doc, g.cache);
    let clips = g.clips.clone();
    let hair_w = hair(painter);
    let mut collector = GridlineCollector {
        doc,
        cache,
        hints: g.hints,
        clips,
        zoom: xf.zoom,
        visiting: vec![it.id],
        emit: |seg_col: Color32, p0: Point, p1: Point| {
            let q0 = xf.to_screen(p0);
            let q1 = xf.to_screen(p1);
            if q0.x.is_finite() && q0.y.is_finite() && q1.x.is_finite() && q1.y.is_finite() && Rect::from_two_pos(q0, q1).expand(1.0).intersects(clip)
            {
                painter.line_segment([q0, q1], Stroke::new(hair_w, seg_col.gamma_multiply(0.4)));
            }
        },
    };
    collector.collect_frame(ft, a * doc.text_xf(it), layer_color(doc, it), 0);
}

/// Non-printing gridlines for table cell boundaries without visible strokes in text frame `it` (#3954).
#[cfg(test)]
pub(super) fn table_gridlines(doc: &Document, cache: &compose::Cache, it: &Item) -> Vec<(Point, Point)> {
    let Some(tf) = it.text_frame().filter(|tf| tf.options.path.is_none()) else { return vec![] };
    let Some(story) = doc.story(tf.story) else { return vec![] };
    let mut hints = TableHintMap::default();
    if !story_table_hint_cached(doc, tf.story, story, &mut hints).any {
        return vec![];
    }
    let cs = cache.get(doc, tf.story, None);
    let Some(ft) = cs.frame(it.id) else { return vec![] };
    let mut out = Vec::new();
    let mut collector =
        GridlineCollector { doc, cache, hints: &mut hints, clips: Vec::new(), zoom: 1.0, visiting: vec![it.id], emit: |_, a, b| out.push((a, b)) };
    collector.collect_frame(ft, Affine::IDENTITY, layer_color(doc, it), 0);
    out
}

/// The X of an empty graphic frame, in its own space: a four-cornered frame joins its opposite
/// corners, so a frame slanted with Direct Selection keeps its X corner to corner, as InDesign
/// draws it; other shapes span their bounds.
pub(super) fn frame_x(it: &Item) -> [(Point, Point); 2] {
    // A rectangle (slanted or not: four corner points, no handles). Ellipses, polygons (a
    // four-sided one is a diamond) and curved paths keep the X across their bounds. Edited points
    // make any of them a path: a four-cornered one whose corners would cross as a plus (a diamond,
    // edited) keeps the bounds too. A rectangle whose points were moved keeps two edges on its
    // bounds (opposite ones when a side was slanted, adjacent ones when one corner moved), which a
    // diamond doesn't have (one of its points moved in line with another gives it one): slanted by
    // about its own width, one of its diagonals is near vertical, and the X still joins its
    // corners (#2280).
    let crosses = |a: Point, b: Point| {
        let d = b - a;
        d.x.abs() > 0.18 * d.hypot() && d.y.abs() > 0.18 * d.hypot()
    };
    if matches!(it.shape, designcraft_doc::Shape::Rectangle | designcraft_doc::Shape::Path)
        && let [sp] = it.path.subpaths.as_slice()
        && sp.closed
        && let [c0, c1, c2, c3] = sp.anchors.as_slice()
        && sp.anchors.iter().all(|a| a.h_in == a.p && a.h_out == a.p)
        && (it.shape == designcraft_doc::Shape::Rectangle
            || edges_on_bounds([c0.p, c1.p, c2.p, c3.p]) >= 2
            || (crosses(c0.p, c2.p) && crosses(c1.p, c3.p)))
    {
        return [(c0.p, c2.p), (c1.p, c3.p)];
    }
    let r = it.inner_bounds();
    [(Point::new(r.x0, r.y0), Point::new(r.x1, r.y1)), (Point::new(r.x1, r.y0), Point::new(r.x0, r.y1))]
}

/// How many edges of the quadrilateral `c` lie along a side of its bounds.
fn edges_on_bounds(c: [Point; 4]) -> usize {
    let (x0, x1) = (c.iter().map(|p| p.x).fold(f64::INFINITY, f64::min), c.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max));
    let (y0, y1) = (c.iter().map(|p| p.y).fold(f64::INFINITY, f64::min), c.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max));
    let eps = 1e-9 * (x1 - x0 + y1 - y0).max(1.0);
    let near = |a: f64, b: f64| (a - b).abs() <= eps;
    let on = |a: Point, b: Point| (near(a.x, b.x) && (near(a.x, x0) || near(a.x, x1))) || (near(a.y, b.y) && (near(a.y, y0) || near(a.y, y1)));
    // Three points in line along a side make a diagonal an edge (a triangle): it keeps the bounds X.
    if on(c[0], c[2]) || on(c[1], c[3]) {
        return 0;
    }
    (0..4).filter(|&k| on(c[k], c[(k + 1) % 4])).count()
}

/// Layer colour of the first selected item: live-corner marks are outlined in it.
pub(super) fn selection_color(app: &DesignApp) -> Color32 {
    let fallback = Color32::from_rgb(79, 153, 255);
    let Some(st) = app.session.active() else { return fallback };
    st.selection.items.first().and_then(|id| st.doc.item(*id)).map_or(fallback, |it| layer_color(&st.doc, it))
}

/// What a link badge shows: the chain of a linked file, or the trouble the Links panel reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LinkBadge {
    Linked,
    Modified,
    Missing,
}

/// Reuse the Links panel's persistent worker and its per-file checks. Both surfaces see the
/// same results, without a second worker or repeated whole-file reads just for canvas badges.
pub(super) fn link_statuses(app: &mut DesignApp, ctx: &egui::Context, doc: &Document) -> std::collections::HashMap<u64, String> {
    if !doc.assets.values().any(|a| a.link.is_some()) {
        return Default::default();
    }
    let Some(st) = app.session.active() else { return Default::default() };
    #[cfg(not(target_arch = "wasm32"))]
    let rows = {
        let doc = std::sync::Arc::clone(&st.doc);
        let snapshot = crate::links_worker::Snapshot {
            key: crate::links_worker::Key::new(st.uid, &doc, st.path.as_deref()),
            doc: std::sync::Arc::clone(&doc),
            cache: std::sync::Arc::clone(&app.session.cache),
            document: st.path.as_ref().map(std::path::PathBuf::from),
        };
        let refresh = app.links_worker.rows(ctx, snapshot);
        if !refresh.verified.is_empty() {
            designcraft_engine::cmd::remember_link_files(&mut app.session, &doc, &refresh.verified);
        }
        refresh.values
    };
    #[cfg(target_arch = "wasm32")]
    let rows = {
        let _ = ctx;
        designcraft_engine::cmd::preview_document_links(doc, &app.session.cache, st.path.as_deref().map(std::path::Path::new))
    };
    rows.iter()
        .filter_map(|row| {
            let id = row["asset"].as_u64()?;
            doc.assets.get(&designcraft_doc::AssetId(id))?.link.as_ref()?;
            Some((id, row["status"].as_str()?.to_owned()))
        })
        .collect()
}

/// Collect visible link badges for a single spread `slot` whose centres lie inside `slot.pasteboard`.
pub(super) fn slot_link_badges(
    doc: &Document,
    slot: &super::SpreadSlot,
    xf: &Xf,
    status: &std::collections::HashMap<u64, String>,
    out: &mut Vec<(Pos2, LinkBadge, Color32)>,
) {
    fn walk(
        doc: &Document,
        xf: &Xf,
        pb: Rect,
        it: &Item,
        a: Affine,
        status: &std::collections::HashMap<u64, String>,
        out: &mut Vec<(Pos2, LinkBadge, Color32)>,
    ) {
        if it.hidden || doc.layer(it.layer).is_some_and(|l| !l.visible) {
            return;
        }
        match &it.content {
            Content::Group { .. } => {
                for c in it.shown_children() {
                    walk(doc, xf, pb, c, a * it.xf, status, out);
                }
            }
            Content::Graphic(g) => {
                if doc.assets.get(&g.asset).is_none_or(|asset| asset.link.is_none()) {
                    return;
                }
                // On the frame's own top edge (rotated with it), 16 px in from its left corner.
                let b = it.inner_bounds();
                let m = a * it.xf;
                let (tl, tr) = (xf.to_screen(m * Point::new(b.x0, b.y0)), xf.to_screen(m * Point::new(b.x1, b.y0)));
                let len = (tr - tl).length();
                if !len.is_finite() {
                    return;
                }
                let at = if len > 0.0 { tl + (tr - tl) / len * 16.0f32.min(len / 2.0) } else { tl };
                if !pb.contains(at) {
                    return;
                }
                let badge = match status.get(&g.asset.0).map(String::as_str) {
                    Some("missing") => LinkBadge::Missing,
                    Some("modified") => LinkBadge::Modified,
                    _ => LinkBadge::Linked,
                };
                out.push((at, badge, layer_color(doc, it)));
            }
            _ => {}
        }
    }
    let Some(sp) = doc.spread(slot.spread) else { return };
    let pb = xf.rect(slot.pasteboard);
    // Parent items shown on the pages (not those a page overrides), as draw_frames finds them.
    for (pi, page) in sp.pages.iter().enumerate() {
        let overridden = doc.overridden_parent_items(slot.spread, pi);
        for (ppi, ppg) in doc.shown_parent_pages(slot.spread, pi) {
            let Some(parent) = doc.parents.get(ppi) else { continue };
            let Some(ppage) = parent.pages.get(ppg) else { continue };
            let dx = page.x - ppage.x;
            for it in &parent.items {
                if (parent.pages.len() > 1 && parent.page_at_x(it.bounds().center().x) != Some(ppg)) || overridden.contains(&it.id) {
                    continue;
                }
                walk(doc, xf, pb, it, slot.xf * Affine::translate((dx, 0.0)), status, out);
            }
        }
    }
    for it in &sp.items {
        walk(doc, xf, pb, it, slot.xf, status, out);
    }
}

/// View › Extras › Show Link Badge: every frame showing a linked file carries a badge on its top
/// edge, near the left corner, in its layer's colour, as InDesign marks placed files. A modified
/// link shows a warning and a missing one a stop instead, as in the Links panel. Returns each
/// badge's screen centre, kind and colour.
#[cfg(test)]
pub(super) fn link_badges(
    doc: &Document,
    layout: &CanvasLayout,
    xf: &Xf,
    status: &std::collections::HashMap<u64, String>,
) -> Vec<(Pos2, LinkBadge, Color32)> {
    let mut out = Vec::new();
    for slot in &layout.slots {
        slot_link_badges(doc, slot, xf, status, &mut out);
    }
    out
}

/// A link badge centred on `c`: two interlocked links on a light halo, so it reads over any
/// picture; a red stop with a question mark for a missing file, a yellow warning for a modified
/// one. Drawn in code.
pub(super) fn draw_link_badge(painter: &egui::Painter, c: Pos2, badge: LinkBadge, col: Color32) {
    match badge {
        LinkBadge::Linked => {
            painter.rect_filled(Rect::from_center_size(c, vec2(24.0, 13.0)), 6.5, super::marks::BADGE_PLATE);
            let dark = |v: u8| (f32::from(v) * 0.55) as u8;
            let ink = Color32::from_rgb(dark(col.r()), dark(col.g()), dark(col.b()));
            for dx in [-4.0, 4.0] {
                painter.rect_stroke(Rect::from_center_size(c + vec2(dx, 0.0), vec2(12.0, 7.0)), 3.5, Stroke::new(1.8, ink), StrokeKind::Middle);
            }
        }
        LinkBadge::Missing => {
            painter.circle_filled(c, 7.0, super::marks::BADGE_RIM);
            painter.circle_filled(c, 6.0, super::marks::MISSING_LINK);
            painter.text(c, egui::Align2::CENTER_CENTER, "?", egui::FontId::proportional(10.0), super::marks::MISSING_LINK_INK);
        }
        LinkBadge::Modified => {
            let tri = |h: f32| vec![c + vec2(0.0, -h), c + vec2(h * 1.1, h * 0.8), c + vec2(-h * 1.1, h * 0.8)];
            painter.add(egui::Shape::convex_polygon(tri(7.5), super::marks::BADGE_RIM, Stroke::NONE));
            painter.add(egui::Shape::convex_polygon(tri(6.0), super::marks::MODIFIED_LINK, Stroke::NONE));
            painter.text(c + vec2(0.0, 1.0), egui::Align2::CENTER_CENTER, "!", egui::FontId::proportional(9.0), super::marks::MODIFIED_LINK_INK);
        }
    }
}

pub(super) fn layer_color(doc: &Document, it: &Item) -> Color32 {
    doc.layer(it.layer).map(|l| c32(l.color)).unwrap_or(Color32::from_rgb(79, 153, 255))
}

/// The screen positions of the handles on a turned object's own box (`None` when it isn't turned),
/// drawing that box in the `outline` colour when given.
fn turned_handles(painter: &egui::Painter, xf: &Xf, it: &Item, a: Affine, outline: Option<Color32>) -> Option<[Pos2; 8]> {
    let m = a * it.xf;
    let hs = designcraft_tools::select::handles(designcraft_tools::select::turned_box(it, m)?).map(|h| xf.to_screen(m * h));
    if let Some(color) = outline {
        painter.add(egui::Shape::closed_line(vec![hs[0], hs[2], hs[4], hs[6]], Stroke::new(1.0, color)));
    }
    Some(hs)
}

/// Draw selection chrome; returns the selection's screen bounds (for the Contextual Task Bar).
pub(super) fn draw_selection(app: &DesignApp, painter: &egui::Painter, xf: &Xf, doc: &Document, layout: &CanvasLayout) -> Option<Rect> {
    let st = app.session.active()?;
    let sel: &Selection = &st.selection;
    let mut text_rect = None;
    // Text selection / caret.
    if let Some(ts) = sel.text {
        draw_text_selection(app, painter, xf, doc, layout, ts, sel.cells);
        let fid = ts.frame.or_else(|| {
            let cs = app.session.cache.get(doc, ts.story, None);
            compose::caret(&cs, ts.focus).and_then(|c| cs.frames.get(c.0)).map(|f| f.frame)
        });
        if let Some(fid) = fid
            && let (Some(it), Some((a, _))) = (doc.item(fid), item_canvas_xf(doc, layout, fid))
        {
            text_rect = Some(xf.rect(a.transform_rect_bbox(it.bounds())));
        }
    } else {
        // Without a caret, the next move into a hidden cell announces it again.
        forget_hidden_cell(painter.ctx());
    }
    let mut union: Option<Rect> = None;
    let mut single_center: Option<Pos2> = None;
    let mut color = super::marks::SELECTION;
    let direct = matches!(app.session.tool_id(), "directSelection" | "pen" | "addAnchor" | "deleteAnchor" | "convertDirection");
    // One turned object: its box and handles turn with it (screen corners of its own box).
    let mut turned: Option<[Pos2; 8]> = None;
    for id in &sel.items {
        let (Some(it), Some((a, _))) = (doc.item(*id), item_canvas_xf(doc, layout, *id)) else { continue };
        color = layer_color(doc, it);
        for poly in path_screen(it, xf, a) {
            painter.add(egui::Shape::line(poly, Stroke::new(1.0, color)));
        }
        let outline = sel.text.is_none() && !direct;
        turned = (sel.items.len() == 1 && !sel.content).then(|| turned_handles(painter, xf, it, a, outline.then_some(color))).flatten();
        if turned.is_none() && sel.items.len() == 1 && outline {
            // InDesign draws a 1 pt bounding box around the selection; with the Direct Selection
            // and pen tools, only the path and its points.
            painter.rect_stroke(xf.rect(a.transform_rect_bbox(it.bounds())), 0.0, Stroke::new(1.0, color), StrokeKind::Middle);
        } else if turned.is_none() && sel.key == Some(*id) {
            // The key object for Align: a thicker bounding box, as in InDesign.
            painter.rect_stroke(xf.rect(a.transform_rect_bbox(it.bounds())), 0.0, Stroke::new(3.0, color), StrokeKind::Middle);
        }
        let b = xf.rect(a.transform_rect_bbox(it.bounds()));
        union = Some(union.map_or(b, |u| u.union(b)));
        if sel.items.len() == 1 {
            single_center = Some(xf.to_screen((a * it.xf) * it.local_bounds().center()));
        }
        // Text frame ports, also of the frames inside a selected group (so an overset frame in a
        // group shows its red mark).
        let mut frames = Vec::new();
        text_frames_in(it, 0, &mut frames);
        for (frame, story) in frames {
            draw_ports(app, painter, xf, doc, layout, frame, story, color);
        }
        if let Content::Graphic(g) = &it.content
            && sel.content
        {
            let gb = xf.rect((a * it.xf).transform_rect_bbox(g.xf.transform_rect_bbox(DRect::new(0.0, 0.0, g.size.0, g.size.1))));
            let brown = Color32::from_rgb(196, 111, 43);
            painter.rect_stroke(gb, 0.0, Stroke::new(1.0, brown), StrokeKind::Middle);
            // Its own handles resize the graphic (InDesign's brown content bounding box).
            if sel.items.len() == 1 {
                for h in designcraft_tools::select::handles(DRect::new(gb.min.x as f64, gb.min.y as f64, gb.max.x as f64, gb.max.y as f64)) {
                    let r = Rect::from_center_size(pos2(h.x as f32, h.y as f32), vec2(6.5, 6.5));
                    painter.rect_filled(r, 0.0, super::marks::HANDLE_FILL);
                    painter.rect_stroke(r, 0.0, Stroke::new(hair(painter), brown), StrokeKind::Inside);
                }
            }
        }
    }
    // A selected anchored object: its bounding box and handles where it sits in the text.
    if let Some(pl) = designcraft_tools::anchored::selected(doc, &app.session.cache, layout, sel.anchored) {
        let r = xf.rect(pl.canvas_rect);
        painter.rect_stroke(r, 0.0, Stroke::new(1.0, color), StrokeKind::Middle);
        painter.rect_filled(Rect::from_center_size(r.center(), vec2(3.5, 3.5)), 0.0, color);
        if !pl.turned {
            // In a nested table, only the handles on the object's visible part (they can be grabbed).
            let shown = xf.rect(pl.hit_rect).expand(1e-3);
            for h in designcraft_tools::select::handles(DRect::new(r.min.x as f64, r.min.y as f64, r.max.x as f64, r.max.y as f64)) {
                if !shown.contains(pos2(h.x as f32, h.y as f32)) {
                    continue;
                }
                let hr = Rect::from_center_size(pos2(h.x as f32, h.y as f32), vec2(6.5, 6.5));
                painter.rect_filled(hr, 0.0, super::marks::HANDLE_FILL);
                painter.rect_stroke(hr, 0.0, Stroke::new(hair(painter), color), StrokeKind::Inside);
            }
        }
    }
    // Direct Selection shows only the handles around the selected anchors, as InDesign; the pen
    // and the anchor tools show every handle they work on.
    let some_handles = app.session.tool_id() == "directSelection";
    if direct {
        // Looked up once per anchor drawn: a large marquee selection stays linear.
        let chosen_set: std::collections::HashSet<(designcraft_doc::ItemId, usize, usize)> = sel.anchors.iter().copied().collect();
        let wrap_chosen: std::collections::HashSet<(designcraft_doc::ItemId, usize, usize)> = sel.wrap_anchors.iter().copied().collect();
        // The Convert Direction Point tool works on paths only, not on text wrap outlines.
        let wrap_points = app.session.tool_id() != "convertDirection";
        for id in &sel.items {
            let (Some(it), Some((a, _))) = (doc.item(*id), item_canvas_xf(doc, layout, *id)) else { continue };
            let m = a * it.xf;
            let col = layer_color(doc, it);
            draw_path_points(painter, xf, &it.path, m, col, some_handles, |si, ai| chosen_set.contains(&(*id, si, ai)));
            // The text wrap outline's points, which the tool edits too.
            if let Some(target) = it.wrap_edit_target(sel.content).filter(|_| wrap_points)
                && let Some(path) = app.session.cache.wrap_edit_path(doc, *id, target)
            {
                let g = if target { it.graphic().map(|g| g.xf).unwrap_or_default() } else { Affine::IDENTITY };
                draw_path_points(painter, xf, &path, m * g, col, some_handles, |si, ai| wrap_chosen.contains(&(*id, si, ai)));
            }
        }
    }
    if let Some(u) = union
        && sel.text.is_none()
        && !direct
    {
        if sel.items.len() > 1 {
            painter.rect_stroke(u, 0.0, Stroke::new(1.0, color), StrokeKind::Middle);
        }
        let hs = 6.5;
        // Centre point. The Selection tool draws the live-corner widget as an overlay.
        let center = single_center.unwrap_or_else(|| u.center());
        painter.rect_filled(Rect::from_center_size(center, vec2(3.5, 3.5)), 0.0, color);
        // A selected placed graphic has its own handles instead of the frame's.
        let graphic_selected =
            sel.content && sel.items.len() == 1 && doc.item(sel.items[0]).is_some_and(|i| matches!(i.content, Content::Graphic(_)));
        let box_handles = turned.unwrap_or_else(|| {
            designcraft_tools::select::handles(DRect::new(u.min.x as f64, u.min.y as f64, u.max.x as f64, u.max.y as f64))
                .map(|h| pos2(h.x as f32, h.y as f32))
        });
        for h in box_handles.into_iter().filter(|_| !graphic_selected) {
            let r = Rect::from_center_size(h, vec2(hs, hs));
            painter.rect_filled(r, 0.0, super::marks::HANDLE_FILL);
            painter.rect_stroke(r, 0.0, Stroke::new(hair(painter), color), StrokeKind::Inside);
        }
    }
    // Threads.
    if app.ui.text_threads || sel.items.iter().any(|i| doc.item(*i).is_some_and(|x| x.is_text_frame())) {
        for id in &sel.items {
            let Some(sid) = doc.item(*id).and_then(|i| i.text_frame()).map(|t| t.story) else { continue };
            let Some(story) = doc.story(sid) else { continue };
            for w in story.frames.windows(2) {
                // From the out port square to the in port square, where `draw_ports` draws them.
                let (Some(a), Some(b)) = (
                    designcraft_tools::thread::port_center(doc, layout, w[0], true, xf.zoom),
                    designcraft_tools::thread::port_center(doc, layout, w[1], false, xf.zoom),
                ) else {
                    continue;
                };
                let col = doc.item(w[0]).map(|i| layer_color(doc, i)).unwrap_or(color);
                painter.line_segment([xf.to_screen(a), xf.to_screen(b)], Stroke::new(1.0, col));
            }
        }
    }
    text_rect.or(union)
}

/// How deep a selected group is walked for the text frames whose ports are drawn.
const PORT_GROUP_DEPTH: usize = 32;

/// The text frames whose ports `draw_selection` draws: the selected text frames and the text
/// frames inside selected groups.
pub(super) fn ported_frames(app: &DesignApp, doc: &Document) -> std::collections::HashSet<designcraft_doc::ItemId> {
    let mut frames = Vec::new();
    if let Some(st) = app.session.active() {
        for it in st.selection.items.iter().filter_map(|id| doc.item(*id)) {
            text_frames_in(it, 0, &mut frames);
        }
    }
    frames.into_iter().map(|(f, _)| f.id).collect()
}

/// Canvas centres of the always-on overset marks among `items`: the out port of every visible
/// frame that ends an overset story, except the frames in `ported`, whose out port `draw_ports`
/// already marks.
pub(super) fn overset_marks<'a>(
    app: &DesignApp,
    doc: &Document,
    layout: &CanvasLayout,
    items: impl IntoIterator<Item = &'a std::sync::Arc<Item>>,
    zoom: f64,
    ported: &std::collections::HashSet<designcraft_doc::ItemId>,
) -> Vec<(&'a Item, Point)> {
    let mut frames = Vec::new();
    overset_frames(app, doc, items, 0, &mut frames);
    frames
        .into_iter()
        .filter(|it| !ported.contains(&it.id))
        .filter_map(|it| Some((it, designcraft_tools::thread::port_center(doc, layout, it.id, true, zoom)?)))
        .collect()
}

/// The visible text frames among `items` (groups walked) that end an overset story.
pub(super) fn overset_frames<'a>(
    app: &DesignApp,
    doc: &Document,
    items: impl IntoIterator<Item = &'a std::sync::Arc<Item>>,
    depth: usize,
    out: &mut Vec<&'a Item>,
) {
    if depth > PORT_GROUP_DEPTH {
        return;
    }
    for it in items {
        overset_frames_in_item(app, doc, it, depth, out);
    }
}

fn overset_frames_in_item<'a>(app: &DesignApp, doc: &Document, it: &'a Item, depth: usize, out: &mut Vec<&'a Item>) {
    if depth > PORT_GROUP_DEPTH || it.hidden || doc.layer(it.layer).is_some_and(|l| !l.visible) {
        return;
    }
    match &it.content {
        Content::Text(tf) => {
            let Some(story) = doc.story(tf.story) else { return };
            if story.frames.last() == Some(&it.id) && app.session.cache.get(doc, tf.story, None).is_overset() {
                out.push(it);
            }
        }
        Content::Group { items } => {
            for child in items {
                overset_frames_in_item(app, doc, child, depth + 1, out);
            }
        }
        _ => {}
    }
}

/// `it` when it is a text frame, or every text frame nested in it when it is a group, each with
/// its story.
pub(super) fn text_frames_in<'a>(it: &'a Item, depth: usize, out: &mut Vec<(&'a Item, designcraft_doc::StoryId)>) {
    match &it.content {
        Content::Text(tf) => out.push((it, tf.story)),
        Content::Group { items } if depth < PORT_GROUP_DEPTH => {
            for child in items {
                text_frames_in(child, depth + 1, out);
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ports(
    app: &DesignApp,
    painter: &egui::Painter,
    xf: &Xf,
    doc: &Document,
    layout: &CanvasLayout,
    it: &Item,
    sid: designcraft_doc::StoryId,
    color: Color32,
) {
    let Some(story) = doc.story(sid) else { return };
    let pos = story.frames.iter().position(|f| *f == it.id).unwrap_or(0);
    let is_last = pos + 1 == story.frames.len();
    let cs = app.session.cache.get(doc, sid, None);
    let overset = is_last && cs.is_overset();
    let s = designcraft_tools::thread::PORT_SIZE_PX as f32;
    // In port on the left edge below the top-left corner; out port on the right edge above the
    // bottom-right corner. The Selection tool hit-tests the same places.
    let port = |out: bool| designcraft_tools::thread::port_center(doc, layout, it.id, out, xf.zoom).map(|c| xf.to_screen(c));
    let (Some(inp), Some(outp)) = (port(false), port(true)) else { return };
    for (c, has_link, is_out) in [(inp, pos > 0, false), (outp, !is_last, true)] {
        let pr = Rect::from_center_size(c, vec2(s, s));
        painter.rect_filled(pr, 0.0, super::marks::HANDLE_FILL);
        painter.rect_stroke(pr, 0.0, Stroke::new(hair(painter), color), StrokeKind::Inside);
        if is_out && overset {
            let red = super::marks::OVERSET;
            painter.line_segment([c - vec2(2.5, 0.0), c + vec2(2.5, 0.0)], Stroke::new(1.5, red));
            painter.line_segment([c - vec2(0.0, 2.5), c + vec2(0.0, 2.5)], Stroke::new(1.5, red));
        } else if has_link {
            painter.add(egui::Shape::convex_polygon(vec![c + vec2(-2.0, -2.5), c + vec2(2.5, 0.0), c + vec2(-2.0, 2.5)], color, Stroke::NONE));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WrapOwner {
    Item(designcraft_doc::ItemId),
    Anchored(designcraft_doc::AnchoredSel),
}

#[derive(Clone)]
struct WrapOutlineEntry {
    owner: WrapOwner,
    color: Color32,
    bounds: DRect,
    rings: Vec<Vec<Point>>,
}

#[derive(Clone, Default)]
struct WrapCache {
    doc: std::sync::Weak<Document>,
    key: (u64, bool, bool, Option<u32>),
    anchored_spreads: std::collections::HashSet<designcraft_doc::SpreadRef>,
    spreads: std::collections::HashMap<designcraft_doc::SpreadRef, std::sync::Arc<Vec<WrapOutlineEntry>>>,
}

#[cfg(test)]
pub(super) fn wrap_cache_spread_ptr(ctx: &egui::Context, pane: u8, spread: designcraft_doc::SpreadRef) -> Option<usize> {
    ctx.data(|d| {
        d.get_temp::<WrapCache>(egui::Id::unique(("wrap_outlines", pane)))
            .and_then(|c| c.spreads.get(&spread).map(|e| std::sync::Arc::as_ptr(e) as usize))
    })
}

/// The anchor points of `path` (drawn through `m`), as Direct Selection shows them: the `chosen`
/// (subpath, anchor) points solid and the others hollow (InDesign); with `some_handles`, only the
/// direction handles [`designcraft_tools::select::handle_shown`] shows, else every handle.
fn draw_path_points(
    painter: &egui::Painter,
    xf: &Xf,
    path: &designcraft_geom::PathData,
    m: Affine,
    col: Color32,
    some_handles: bool,
    chosen: impl Fn(usize, usize) -> bool,
) {
    for (si, sp) in path.subpaths.iter().enumerate() {
        for (ai, an) in sp.anchors.iter().enumerate() {
            let p = xf.to_screen(m * an.p);
            let shown = |out: bool| !some_handles || designcraft_tools::select::handle_shown(sp.anchors.len(), sp.closed, ai, out, |a| chosen(si, a));
            for (h, has) in [(an.h_in, an.has_in() && shown(false)), (an.h_out, an.has_out() && shown(true))] {
                if has {
                    let hp = xf.to_screen(m * h);
                    painter.line_segment([p, hp], Stroke::new(1.0, col));
                    painter.circle_filled(hp, 2.5, col);
                }
            }
            let r = Rect::from_center_size(p, vec2(5.0, 5.0));
            painter.rect_filled(r, 0.0, if chosen(si, ai) { col } else { super::marks::HANDLE_FILL });
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, col), StrokeKind::Inside);
        }
    }
}

/// Visual indicator for Text Wrap (the offset boundary around wrapping objects, groups, placed
/// graphics, and wrapping anchored objects). Drawn in Normal mode when Frame Edges are on, or
/// for selected items when Frame Edges are off.
pub(super) fn draw_text_wraps(app: &DesignApp, painter: &egui::Painter, xf: &Xf, doc: &Document, layout: &CanvasLayout) {
    let Some(st) = app.session.active() else { return };
    let show_all = app.ui.frame_edges;
    if !show_all && st.selection.items.is_empty() && st.selection.anchored.is_none() {
        return;
    }
    let cataloged = designcraft_fonts::FontDb::global().system_fonts_cataloged();
    let key = (st.uid, st.editing_parents, cataloged, st.fonts.as_ref().map(|f| f.0));
    let cache_id = egui::Id::unique(("wrap_outlines", app.pane));
    let mut cache = painter.ctx().data(|d| d.get_temp::<WrapCache>(cache_id)).unwrap_or_default();
    if cache.key != key || !cache.doc.upgrade().is_some_and(|d| std::sync::Arc::ptr_eq(&d, &st.doc)) {
        cache.doc = std::sync::Arc::downgrade(&st.doc);
        cache.key = key;
        cache.spreads.clear();
        cache.anchored_spreads.clear();
        if doc.has_anchored_items() {
            for story in doc.stories.values().filter(|s| story_has_wrapping_objects(doc, s)) {
                for fid in &story.frames {
                    if let Some(loc) = doc.find(*fid) {
                        cache.anchored_spreads.insert(loc.spread);
                    }
                }
            }
        }
    }
    let clip = painter.clip_rect();
    let selected_items = (!show_all).then(|| selected_item_ids(doc, &st.selection));
    let selected_anchored = st.selection.anchored;
    let stroke_w = hair(painter);

    for slot in &layout.slots {
        let slot_clip = xf.rect(slot.pasteboard).intersect(clip);
        if !slot_clip.is_positive() {
            continue;
        }
        let entries = if let Some(cached) = cache.spreads.get(&slot.spread) {
            if cached.is_empty() {
                continue;
            }
            std::sync::Arc::clone(cached)
        } else {
            let Some(sp) = doc.spread(slot.spread) else { continue };
            let spread_has_anchored = cache.anchored_spreads.contains(&slot.spread);
            let spread_has_item_wrap = sp.items.iter().any(|it| item_has_visible_wrap(doc, it, 0));
            if !spread_has_item_wrap && !spread_has_anchored {
                cache.spreads.insert(slot.spread, std::sync::Arc::new(Vec::new()));
                continue;
            }
            let item_rough = sp.items.iter().any(|it| item_rough_in_view(doc, xf, slot_clip, slot.xf, it, Affine::IDENTITY, 0));
            let anchored_rough = spread_has_anchored && anchored_rough_in_view(app, doc, xf, slot_clip, slot);
            if !item_rough && !anchored_rough {
                continue;
            }
            let mut built = Vec::new();
            for it in &sp.items {
                collect_item_wraps(doc, it, Affine::IDENTITY, None, 0, &mut built);
            }
            if spread_has_anchored {
                collect_anchored_wraps(app, doc, slot.spread, &mut built);
            }
            let arc = std::sync::Arc::new(built);
            cache.spreads.insert(slot.spread, std::sync::Arc::clone(&arc));
            arc
        };

        let slot_painter = painter.with_clip_rect(slot_clip);
        for entry in entries.iter() {
            if let Some(sel_ids) = &selected_items {
                let shown = match entry.owner {
                    WrapOwner::Item(id) => sel_ids.contains(&id),
                    WrapOwner::Anchored(a) => selected_anchored == Some(a),
                };
                if !shown {
                    continue;
                }
            }
            if !in_view(xf, slot_clip, slot.xf.transform_rect_bbox(entry.bounds), EDGE_MARGIN) {
                continue;
            }
            let stroke = Stroke::new(stroke_w, entry.color.gamma_multiply(0.65));
            for ring in &entry.rings {
                let pts: Vec<Pos2> = ring.iter().map(|&p| xf.to_screen(slot.xf * p)).collect();
                if pts.len() >= 2 && pts.iter().all(|q| q.x.is_finite() && q.y.is_finite()) {
                    slot_painter.add(egui::Shape::line(pts, stroke));
                }
            }
        }
    }
    painter.ctx().data_mut(|d| d.insert_temp(cache_id, cache));
}

fn selected_item_ids(doc: &Document, sel: &Selection) -> std::collections::HashSet<designcraft_doc::ItemId> {
    let mut out = std::collections::HashSet::new();
    for &id in &sel.items {
        if let Some(it) = doc.item(id) {
            collect_selected_descendants(it, 0, &mut out);
        } else {
            out.insert(id);
        }
    }
    out
}

fn collect_selected_descendants(it: &Item, depth: usize, out: &mut std::collections::HashSet<designcraft_doc::ItemId>) {
    out.insert(it.id);
    if depth >= PORT_GROUP_DEPTH {
        return;
    }
    if matches!(it.content, Content::Group { .. }) {
        for c in it.shown_children() {
            collect_selected_descendants(c, depth + 1, out);
        }
    }
}

fn story_has_wrapping_objects(doc: &Document, story: &designcraft_doc::Story) -> bool {
    story.objects.iter().any(|o| item_has_visible_wrap(doc, &o.item, 0))
}

fn item_has_visible_wrap(doc: &Document, it: &Item, depth: usize) -> bool {
    if depth > PORT_GROUP_DEPTH || it.hidden || doc.layer(it.layer).is_some_and(|l| !l.visible) {
        return false;
    }
    if it.has_wrap() {
        return true;
    }
    matches!(it.content, Content::Group { .. }) && it.shown_children().any(|c| item_has_visible_wrap(doc, c, depth + 1))
}

fn rough_wrap_rect(b: DRect, wrap: &designcraft_doc::TextWrap, xf: Affine) -> DRect {
    if let Some(p) = &wrap.path {
        return p.transformed(xf).bounds().unwrap_or(DRect::ZERO);
    }
    let pad = wrap.offsets.iter().copied().filter(|v| v.is_finite() && *v > 0.0).fold(0.0, f64::max) * 2.0;
    b.inflate(pad, pad)
}

fn item_rough_in_view(doc: &Document, xf: &Xf, clip: Rect, slot_xf: Affine, it: &Item, parent: Affine, depth: usize) -> bool {
    if depth > PORT_GROUP_DEPTH || it.hidden || doc.layer(it.layer).is_some_and(|l| !l.visible) {
        return false;
    }
    let item_xf = parent * it.xf;
    let item_bounds = || {
        if it.shape == designcraft_doc::Shape::Group {
            parent.transform_rect_bbox(it.bounds())
        } else {
            it.path.transformed(item_xf).bounds().unwrap_or(DRect::ZERO)
        }
    };
    if it.wrap.mode != designcraft_doc::WrapMode::None
        && in_view(xf, clip, slot_xf.transform_rect_bbox(rough_wrap_rect(item_bounds(), &it.wrap, item_xf)), EDGE_MARGIN)
    {
        return true;
    }
    match &it.content {
        Content::Graphic(g) if g.wrap.mode != designcraft_doc::WrapMode::None => {
            in_view(xf, clip, slot_xf.transform_rect_bbox(rough_wrap_rect(item_bounds(), &g.wrap, item_xf * g.xf)), EDGE_MARGIN)
        }
        Content::Group { .. } => it.shown_children().any(|c| item_rough_in_view(doc, xf, clip, slot_xf, c, item_xf, depth + 1)),
        _ => false,
    }
}

fn visible_item_at<'a>(doc: &'a Document, loc: &designcraft_doc::ItemLoc) -> Option<&'a Item> {
    let sp = doc.spread(loc.spread)?;
    let mut it: &Item = sp.items.get(*loc.path.first()?)?;
    if it.hidden || doc.layer(it.layer).is_some_and(|l| !l.visible) {
        return None;
    }
    for &i in loc.path.get(1..)? {
        let child = it.children().get(i)?;
        if !it.shown_children().any(|shown| std::ptr::eq(shown, child)) {
            return None;
        }
        it = child.as_ref();
        if it.hidden || doc.layer(it.layer).is_some_and(|l| !l.visible) {
            return None;
        }
    }
    Some(it)
}

fn for_each_placed_wrapping_anchored(
    app: &DesignApp,
    doc: &Document,
    spread: designcraft_doc::SpreadRef,
    mut f: impl FnMut(WrapOwner, &Item, Affine),
) {
    for (sid, story) in &doc.stories {
        if !story_has_wrapping_objects(doc, story) {
            continue;
        }
        if !story.frames.iter().any(|fid| doc.find(*fid).is_some_and(|loc| loc.spread == spread)) {
            continue;
        }
        let cs = app.session.cache.get(doc, *sid, None);
        for ft in cs.frames.iter().filter(|ft| !ft.objects.is_empty()) {
            let Some(loc) = doc.find(ft.frame) else { continue };
            if loc.spread != spread {
                continue;
            }
            let Some(frame) = visible_item_at(doc, &loc) else { continue };
            let fxf = doc.parent_xf(&loc) * doc.text_xf(frame);
            for o in &ft.objects {
                if item_has_visible_wrap(doc, &o.object.item, 0) {
                    let owner = WrapOwner::Anchored(designcraft_doc::AnchoredSel { story: *sid, index: o.index, cell: None });
                    f(owner, &o.object.item, fxf * Affine::translate(o.origin.to_vec2()));
                }
            }
        }
    }
}

fn anchored_rough_in_view(app: &DesignApp, doc: &Document, xf: &Xf, clip: Rect, slot: &super::SpreadSlot) -> bool {
    let mut visible = false;
    for_each_placed_wrapping_anchored(app, doc, slot.spread, |_, item, parent| {
        if !visible && item_rough_in_view(doc, xf, clip, slot.xf, item, parent, 0) {
            visible = true;
        }
    });
    visible
}

fn collect_anchored_wraps(app: &DesignApp, doc: &Document, spread: designcraft_doc::SpreadRef, out: &mut Vec<WrapOutlineEntry>) {
    for_each_placed_wrapping_anchored(app, doc, spread, |owner, item, parent| {
        collect_item_wraps(doc, item, parent, Some(owner), 0, out);
    });
}

fn collect_item_wraps(doc: &Document, it: &Item, parent: Affine, owner_override: Option<WrapOwner>, depth: usize, out: &mut Vec<WrapOutlineEntry>) {
    if depth > PORT_GROUP_DEPTH || it.hidden || doc.layer(it.layer).is_some_and(|l| !l.visible) {
        return;
    }
    let owner = owner_override.unwrap_or(WrapOwner::Item(it.id));
    let color = layer_color(doc, it);
    if it.wrap.mode != designcraft_doc::WrapMode::None {
        let rings = compose::wrap_outline(doc, it, parent);
        if let Some(bounds) = rings_bounds(&rings) {
            out.push(WrapOutlineEntry { owner, color, bounds, rings });
        }
    }
    match &it.content {
        Content::Graphic(g) if g.wrap.mode != designcraft_doc::WrapMode::None => {
            let rings = compose::graphic_wrap_outline(doc, it, parent);
            if let Some(bounds) = rings_bounds(&rings) {
                out.push(WrapOutlineEntry { owner, color, bounds, rings });
            }
        }
        Content::Group { .. } => {
            let next_parent = parent * it.xf;
            for c in it.shown_children() {
                collect_item_wraps(doc, c, next_parent, owner_override, depth + 1, out);
            }
        }
        _ => {}
    }
}

fn rings_bounds(rings: &[Vec<Point>]) -> Option<DRect> {
    let mut pts = rings.iter().flatten();
    let &p0 = pts.next()?;
    Some(pts.fold(DRect::from_points(p0, p0), |r, &p| r.union_pt(p)))
}

#[cfg(test)]
mod clip_tests {
    use super::*;

    fn poly_from_pts(pts: &[(f64, f64)]) -> ClipPoly {
        let mut edges = Vec::with_capacity(pts.len());
        let mut bbox: Option<DRect> = None;
        for w in pts.windows(2) {
            let (a, b) = (Point::new(w[0].0, w[0].1), Point::new(w[1].0, w[1].1));
            edges.push((a, b));
            let r = DRect::from_points(a, b);
            bbox = Some(bbox.map_or(r, |acc| acc.union(r)));
        }
        if let (Some(&first), Some(&last)) = (pts.first(), pts.last())
            && first != last
        {
            let (a, b) = (Point::new(last.0, last.1), Point::new(first.0, first.1));
            edges.push((a, b));
            let r = DRect::from_points(a, b);
            bbox = Some(bbox.map_or(r, |acc| acc.union(r)));
        }
        ClipPoly { bbox: bbox.unwrap(), edges }
    }

    #[test]
    fn clip_sweep_handles_vertices_grazes_concave_spans_and_edges() {
        let diamond = poly_from_pts(&[(5.0, 0.0), (10.0, 5.0), (5.0, 10.0), (0.0, 5.0)]);
        let mut out = Vec::new();
        clip_segment_to_poly(&diamond, Point::new(-5.0, 5.0), Point::new(15.0, 5.0), &mut out);
        assert_eq!(out, vec![(Point::new(0.0, 5.0), Point::new(10.0, 5.0))]);

        out.clear();
        clip_segment_to_poly(&diamond, Point::new(-5.0, 0.0), Point::new(15.0, 0.0), &mut out);
        assert!(out.is_empty(), "top vertex graze must emit nothing: {out:?}");

        let concave = poly_from_pts(&[(0.0, 0.0), (3.0, 0.0), (3.0, 6.0), (7.0, 6.0), (7.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        out.clear();
        clip_segment_to_poly(&concave, Point::new(-2.0, 3.0), Point::new(12.0, 3.0), &mut out);
        assert_eq!(out, vec![(Point::new(0.0, 3.0), Point::new(3.0, 3.0)), (Point::new(7.0, 3.0), Point::new(10.0, 3.0))]);

        let rect = poly_from_pts(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        for y in [0.0, 5.0, 10.0] {
            out.clear();
            clip_segment_to_poly(&rect, Point::new(-5.0, y), Point::new(15.0, y), &mut out);
            assert_eq!(out, vec![(Point::new(0.0, y), Point::new(10.0, y))], "y={y}");
        }
        out.clear();
        clip_segment_to_poly(&rect, Point::new(2.0, 5.0), Point::new(8.0, 5.0), &mut out);
        assert_eq!(out, vec![(Point::new(2.0, 5.0), Point::new(8.0, 5.0))]);

        let nearly_collinear = poly_from_pts(&[(0.0, -5e-7), (10.0, 5e-7), (10.0, 10.0), (0.0, 10.0)]);
        out.clear();
        clip_segment_to_poly(&nearly_collinear, Point::new(-5.0, 0.0), Point::new(20.0, 0.0), &mut out);
        assert_eq!(out, vec![(Point::new(0.0, 0.0), Point::new(10.0, 0.0))]);

        out.clear();
        clip_segment_to_poly(&nearly_collinear, Point::new(6.0, 0.0), Point::new(20.0, 0.0), &mut out);
        assert_eq!(out, vec![(Point::new(6.0, 0.0), Point::new(10.0, 0.0))]);

        let zero_touch = poly_from_pts(&[(0.0, 0.0), (10.0, 5e-7), (10.0, 10.0), (0.0, 10.0)]);
        out.clear();
        clip_segment_to_poly(&zero_touch, Point::new(-5.0, 0.0), Point::new(20.0, 0.0), &mut out);
        assert_eq!(out, vec![(Point::new(0.0, 0.0), Point::new(10.0, 0.0))]);
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use serde_json::json;

    use super::*;

    /// The overset dot of a cell smaller than the dot's inset on screen still paints inside the
    /// cell, at any view turn.
    #[test]
    fn the_overset_dot_stays_inside_a_tiny_cell() {
        let cell = DRect::new(100.0, 100.0, 140.0, 103.0);
        for rot in 0..4 {
            let xf = Xf { min: Pos2::ZERO, origin: Point::new(0.0, 0.0), zoom: 1.0, rot, pivot: pos2(400.0, 300.0) };
            let (dot, radius) = overset_dot(&xf, Affine::IDENTITY, cell);
            let corners = [(cell.x0, cell.y0), (cell.x1, cell.y1)].map(|(x, y)| xf.to_screen(Point::new(x, y)));
            let screen = egui::Rect::from_two_pos(corners[0], corners[1]).expand(1e-3);
            assert!(radius > 0.0, "turn {rot}: the dot shows");
            assert!(screen.shrink(radius).contains(dot), "turn {rot}: the dot at {dot:?}, radius {radius}, paints outside the cell {screen:?}");
        }
    }

    #[test]
    fn the_overset_mark_appears_only_at_an_overset_cell() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let frame = app.run("frame.create", json!({"rect": [100, 100, 400, 400], "content": "text"})).unwrap();
        let fid = designcraft_doc::ItemId(frame["id"].as_u64().unwrap());
        let table = app.run("table.insert", json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
        let sid = app.session.doc().unwrap().doc.item(fid).unwrap().text_frame().unwrap().story;
        let cell = json!({"story": sid.0, "table": table, "row": 0, "col": 0});
        let with = |extra: serde_json::Value| {
            let mut p = cell.clone();
            p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            p
        };
        app.run("table.setCell", with(json!({"text": "Overset"}))).unwrap();
        app.run("table.setRowHeight", with(json!({"height": 3, "mode": "exactly"}))).unwrap();
        app.run("edit.deselectAll", json!({})).unwrap();
        assert_eq!(app.run("table.get", cell.clone()).unwrap()["oversetCells"], json!([[0, 0]]), "the 3 pt Exactly row must overset the cell");

        let setup = egui_kittest::wgpu::default_wgpu_setup();
        let instance = pollster::block_on(setup.new_instance());
        let config = egui_wgpu::WgpuConfiguration { wgpu_setup: setup, ..Default::default() };
        let renderer = match pollster::block_on(egui_wgpu::RenderState::create(&config, &instance, None, egui_wgpu::RendererOptions::PREDICTABLE)) {
            Ok(state) => egui_kittest::wgpu::WgpuTestRenderer::from_render_state(state),
            Err(egui_wgpu::WgpuError::CustomNativeAdapterSelectionError(reason))
                if reason == "No adapter found" && (cfg!(target_os = "freebsd") || std::env::var_os("CI").is_none()) =>
            {
                eprintln!("skipped: no offscreen GPU adapter");
                return;
            }
            Err(error) => panic!("failed to initialize offscreen renderer: {error}"),
        };
        let mut h = crate::test_window::builder().with_size(vec2(1440.0, 900.0)).with_pixels_per_point(1.0).renderer(renderer).build_ui_state(
            |ui, app: &mut DesignApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
        h.run_steps(4);
        // The dot's place: in from the overset cell's bottom-right corner.
        let spot = {
            let app = h.state();
            let doc = &app.session.doc().unwrap().doc;
            let layout = CanvasLayout::new(doc, false);
            let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
            let (a, _) = item_canvas_xf(doc, &layout, fid).unwrap();
            let cs = app.session.cache.get(doc, sid, None);
            let r = cs.frame(fid).unwrap().tables[0].cells[0].rect;
            overset_dot(&xf, a * doc.text_xf(doc.item(fid).unwrap()), r).0
        };
        let red = |h: &mut Harness<'_, DesignApp>| {
            let img = h.render().expect("render UI screenshot");
            let px = img.get_pixel(spot.x.round() as u32, spot.y.round() as u32).0;
            px[0] > 180 && px[1] < 100 && px[2] < 100
        };
        assert!(red(&mut h), "no overset mark at {spot:?}");

        h.state_mut().run("table.setRowHeight", with(json!({"mode": "atLeast"}))).unwrap();
        h.run_steps(2);
        assert!(!red(&mut h), "the mark stays after the cell fits");
    }
}
