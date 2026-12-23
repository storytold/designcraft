use super::parents::parent_spread_index;
use super::{Margins, Result, Session, Value, bad, has_doc, json};

#[derive(Clone, Debug)]
pub(super) struct PageBox {
    pub spread: designcraft_doc::SpreadRef,
    pub id: designcraft_doc::PageId,
    pub bounds: designcraft_geom::Rect,
    pub margin: designcraft_geom::Rect,
    pub width: f64,
    pub height: f64,
    guide_positions: Vec<f64>,
}

/// Each page's bounds, margin box, and page dimensions, by spread and page id.
pub(super) fn margin_boxes(d: &designcraft_doc::Document) -> Vec<PageBox> {
    d.spread_refs()
        .filter_map(|r| d.spread(r).map(|sp| (r, sp)))
        .flat_map(|(r, sp)| {
            sp.pages.iter().map(move |pg| PageBox {
                spread: r,
                id: pg.id,
                bounds: pg.bounds(),
                margin: pg.margin_rect(),
                width: pg.width,
                height: pg.height,
                guide_positions: pg.guides.iter().map(|guide| guide.position).collect(),
            })
        })
        .collect()
}

/// Deepest group nesting the adjust walkers visit; the same limit the document model allows.
const MAX_ADJUST_DEPTH: usize = 64;

/// Options controlling Layout Adjustment (`layout.adjust`).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct AdjustOptions {
    pub adjust_font_size: bool,
    pub font_limits: Option<(f64, f64)>,
    pub adjust_locked_content: bool,
}

/// Layout Adjustment: objects on each page move and resize from its old margin box to its new
/// one (content keeps its size; frames that auto-fit refit).
pub(super) fn adjust_layout(d: &mut designcraft_doc::Document, before: &[PageBox]) {
    adjust_layout_with(d, before, AdjustOptions::default());
}

/// Groups page boxes by spread while preserving original spread and within-spread page order.
fn group_pages_by_spread(
    pages: &[PageBox],
) -> (Vec<designcraft_doc::SpreadRef>, std::collections::HashMap<designcraft_doc::SpreadRef, Vec<&PageBox>>) {
    let mut order = Vec::new();
    let mut by_spread: std::collections::HashMap<designcraft_doc::SpreadRef, Vec<&PageBox>> = std::collections::HashMap::new();
    for pb in pages {
        by_spread
            .entry(pb.spread)
            .or_insert_with(|| {
                order.push(pb.spread);
                Vec::new()
            })
            .push(pb);
    }
    (order, by_spread)
}

/// Picks the page on a spread that owns horizontal coordinate `x`, matching `Spread::page_at_x`:
/// half-open page bounds `[x0, x1)`, falling back to the nearest page bounds on the pasteboard.
fn page_for_x<'a>(pages: &[&'a PageBox], x: f64) -> Option<&'a PageBox> {
    pages
        .iter()
        .copied()
        .find(|p| x >= p.bounds.x0 && x < p.bounds.x1)
        .or_else(|| pages.iter().copied().min_by(|a, b| dist(a.bounds, x).total_cmp(&dist(b.bounds, x))))
}

/// Captures each top-level item's page assignment from `before` page bounds before any page
/// geometry or spread layout changes. Locked items are assigned too: they keep their place on
/// their page while it moves.
pub(super) fn assign_items(d: &designcraft_doc::Document, before: &[PageBox]) -> Vec<(designcraft_doc::PageId, designcraft_doc::ItemId)> {
    let (spread_order, by_spread) = group_pages_by_spread(before);
    let mut assigned = Vec::new();
    for r in spread_order {
        let Some(sp) = d.spread(r) else { continue };
        let Some(pages) = by_spread.get(&r) else { continue };
        for it in &sp.items {
            let c = it.bounds().center();
            // Pages share a spread side by side: prefer the page whose bounds contain the centre's x.
            if let Some(target) = page_for_x(pages, c.x) {
                assigned.push((target.id, it.id));
            }
        }
    }
    assigned
}

/// Shifts each page box's bounds and `margin` by the translation `Document::repaginate` already
/// applied to its items (from `before` page origins to the current page origins in `d`).
pub(super) fn shift_page_boxes_for_repagination(d: &designcraft_doc::Document, before: &[PageBox]) -> Vec<PageBox> {
    let cur_x: std::collections::HashMap<designcraft_doc::PageId, f64> =
        d.spread_refs().filter_map(|r| d.spread(r)).flat_map(|sp| sp.pages.iter().map(|pg| (pg.id, pg.x))).collect();
    before
        .iter()
        .map(|pb| {
            let mut shifted = pb.clone();
            if let Some(&cx) = cur_x.get(&pb.id) {
                let dx = cx - pb.bounds.x0;
                shifted.margin = designcraft_geom::Rect::new(pb.margin.x0 + dx, pb.margin.y0, pb.margin.x1 + dx, pb.margin.y1);
                shifted.bounds = designcraft_geom::Rect::new(pb.bounds.x0 + dx, pb.bounds.y0, pb.bounds.x1 + dx, pb.bounds.y1);
            }
            shifted
        })
        .collect()
}

/// Layout Adjustment with explicit options, deriving page assignments from `before`.
pub(super) fn adjust_layout_with(d: &mut designcraft_doc::Document, before: &[PageBox], opts: AdjustOptions) {
    let assigned = assign_items(d, before);
    adjust_layout_assigned(d, before, &assigned, opts);
}

/// How far a page's origin moved between two of its boxes: what its locked content follows.
fn origin_shift(old: &PageBox, new: &PageBox) -> designcraft_geom::Affine {
    let (dx, dy) = (new.bounds.x0 - old.bounds.x0, new.bounds.y0 - old.bounds.y0);
    if dx.is_finite() && dy.is_finite() { designcraft_geom::Affine::translate((dx, dy)) } else { designcraft_geom::Affine::IDENTITY }
}

/// Layout Adjustment using pre-captured page assignments so spread relayout or repagination
/// cannot reassign items to another page.
pub(super) fn adjust_layout_assigned(
    d: &mut designcraft_doc::Document,
    before: &[PageBox],
    assigned: &[(designcraft_doc::PageId, designcraft_doc::ItemId)],
    opts: AdjustOptions,
) {
    adjust_layout_impl(d, before, before, assigned, opts);
}

/// Layout Adjustment after `Document::repaginate()`, using repagination-shifted boxes for items
/// (already translated to their new page origins) and unshifted boxes for guides (which
/// `adjust_guides` takes back to where they were before their page moved).
pub(super) fn adjust_layout_repaginated(
    d: &mut designcraft_doc::Document,
    item_before: &[PageBox],
    guide_before: &[PageBox],
    assigned: &[(designcraft_doc::PageId, designcraft_doc::ItemId)],
) {
    adjust_layout_impl(d, item_before, guide_before, assigned, AdjustOptions::default());
}

fn adjust_layout_impl(
    d: &mut designcraft_doc::Document,
    item_before: &[PageBox],
    guide_before: &[PageBox],
    assigned: &[(designcraft_doc::PageId, designcraft_doc::ItemId)],
    opts: AdjustOptions,
) {
    use designcraft_geom::Affine;
    let after = margin_boxes(d);
    let after_by_id: std::collections::HashMap<designcraft_doc::PageId, &PageBox> = after.iter().map(|pb| (pb.id, pb)).collect();
    let mut assigned_by_page: std::collections::HashMap<designcraft_doc::PageId, Vec<designcraft_doc::ItemId>> = std::collections::HashMap::new();
    for &(pid, id) in assigned {
        assigned_by_page.entry(pid).or_default().push(id);
    }
    let locked_layers: Vec<designcraft_doc::LayerId> =
        if opts.adjust_locked_content { Vec::new() } else { d.layers.iter().filter(|l| l.locked).map(|l| l.id).collect() };
    adjust_guides(d, guide_before, &after_by_id, opts.adjust_locked_content);
    let mut story_frame_scales: std::collections::BTreeMap<designcraft_doc::StoryId, Vec<(designcraft_doc::ItemId, f64)>> =
        std::collections::BTreeMap::new();
    let story_filter = if opts.adjust_locked_content { StoryFilter::All } else { StoryFilter::UnlockedOnly };
    for old in item_before {
        let Some(&new) = after_by_id.get(&old.id) else { continue };
        let (om, nm) = (old.margin, new.margin);
        let margin_changed = om != nm && om.width() >= 1e-6 && om.height() >= 1e-6 && nm.width() >= 1e-6 && nm.height() >= 1e-6;
        let page_sx = if old.width >= 1e-6 && new.width >= 1e-6 { new.width / old.width } else { 1.0 };
        let page_sy = if old.height >= 1e-6 && new.height >= 1e-6 { new.height / old.height } else { 1.0 };
        let font_scale = (page_sx * page_sy).sqrt();
        let shift = origin_shift(old, new);
        if !margin_changed && !opts.adjust_font_size && shift == Affine::IDENTITY {
            continue;
        }
        let Some(ids) = assigned_by_page.get(&old.id) else { continue };
        let m = if margin_changed {
            let sx = nm.width() / om.width();
            let sy = nm.height() / om.height();
            Affine::translate((nm.x0, nm.y0)) * Affine::scale_non_uniform(sx, sy) * Affine::translate((-om.x0, -om.y0))
        } else {
            Affine::IDENTITY
        };
        for &id in ids {
            let Some(it) = d.item_mut(id) else { continue };
            if !opts.adjust_locked_content && (it.locked || locked_layers.contains(&it.layer)) {
                // Locked content keeps its size and its place on the page, wherever the page goes.
                if shift != Affine::IDENTITY {
                    adjust_item(it, ItemMove { m: shift, shift }, true, &locked_layers, 0);
                }
                continue;
            }
            if margin_changed {
                adjust_item(it, ItemMove { m, shift }, opts.adjust_locked_content, &locked_layers, 0);
            }
            if opts.adjust_font_size
                && let Some(it) = d.item(id)
            {
                let mut frames = Vec::new();
                collect_story_frames(it, story_filter, false, &locked_layers, 0, &mut frames);
                for (sid, fid) in frames {
                    story_frame_scales.entry(sid).or_default().push((fid, font_scale));
                }
            }
        }
    }
    if opts.adjust_font_size && !story_frame_scales.is_empty() {
        // Resolve each story's font scale from its first frame in thread order, including a
        // unit (1.0) ratio so continuation frames on resized pages cannot override it.
        let mut story_scales: std::collections::BTreeMap<designcraft_doc::StoryId, f64> = std::collections::BTreeMap::new();
        for (sid, collected) in story_frame_scales {
            let scale = d
                .story(sid)
                .and_then(|st| st.frames.iter().find_map(|fid| collected.iter().find(|&&(f, _)| f == *fid).map(|&(_, s)| s)))
                .or_else(|| collected.first().map(|&(_, s)| s));
            if let Some(scale) = scale {
                story_scales.insert(sid, scale);
            }
        }
        let locked_stories = if opts.adjust_locked_content { std::collections::BTreeSet::new() } else { collect_locked_stories(d, &locked_layers) };
        if !locked_stories.is_empty() {
            story_scales.retain(|sid, _| !locked_stories.contains(sid));
        }
        expand_anchored_stories(d, story_filter, &locked_layers, &locked_stories, &mut story_scales);
        story_scales.retain(|_, scale| scale.is_finite() && (*scale - 1.0).abs() >= 1e-6);
        // The endnote frame's story is made again from the endnotes after every edit, so its own
        // text can't keep a size. The endnotes are set in it: they take its frame's scale (none
        // when that frame is locked or stays), whichever frames their references are in.
        let endnote_scale = d.endnote_story.and_then(|sid| story_scales.remove(&sid));
        let styles = d.styles.clone();
        let fs = FontScaling { styles: &styles, limits: opts.font_limits, locked_ok: opts.adjust_locked_content, locked_layers: &locked_layers };
        for (sid, scale) in story_scales {
            if let Some(story) = d.story_mut(sid) {
                scale_story_fonts(story, &fs, scale, None, 0);
            }
        }
        if let Some(scale) = endnote_scale {
            let shown_in = designcraft_doc::ParaFormat { style: d.endnote_options.para_style.clone(), ..Default::default() };
            let with_endnotes: Vec<designcraft_doc::StoryId> = d.stories.values().filter(|st| !st.endnotes.is_empty()).map(|st| st.id).collect();
            for sid in with_endnotes {
                let Some(story) = d.story_mut(sid) else { continue };
                for n in &mut story.endnotes {
                    scale_story_fonts(&mut std::sync::Arc::make_mut(n).text, &fs, scale, Some(&shown_in), 1);
                }
                story.rev = story.rev.wrapping_add(1);
            }
        }
    }
}

/// Repositions eligible ruler guides proportionally between `before` and `after` margin boxes.
fn adjust_guides(
    d: &mut designcraft_doc::Document,
    before: &[PageBox],
    after_by_id: &std::collections::HashMap<designcraft_doc::PageId, &PageBox>,
    locked_ok: bool,
) {
    // Respect per-layer Lock Guides as well as Layer.locked; visibility/show_guides stay unaffected
    // so hidden unlocked guides still move with the layout.
    let locked_guide_layers: Vec<designcraft_doc::LayerId> =
        if locked_ok { Vec::new() } else { d.layers.iter().filter(|l| l.locked || l.lock_guides).map(|l| l.id).collect() };
    let before_by_id: std::collections::HashMap<designcraft_doc::PageId, &PageBox> = before.iter().map(|pb| (pb.id, pb)).collect();
    let (_, by_spread) = group_pages_by_spread(before);
    let valid_pair = |pid: designcraft_doc::PageId| -> Option<(designcraft_geom::Rect, designcraft_geom::Rect)> {
        let old = before_by_id.get(&pid)?;
        let new = after_by_id.get(&pid)?;
        let (om, nm) = (old.margin, new.margin);
        if om == nm || om.width() < 1e-6 || om.height() < 1e-6 || nm.width() < 1e-6 || nm.height() < 1e-6 {
            return None;
        }
        Some((om, nm))
    };
    // A locked guide keeps its distance from its page's edge: it moves only as far as the page.
    let page_shift = |pid: designcraft_doc::PageId| -> Option<(f64, f64)> {
        let (old, new) = (before_by_id.get(&pid)?, after_by_id.get(&pid)?);
        Some((new.bounds.x0 - old.bounds.x0, new.bounds.y0 - old.bounds.y0))
    };
    let spread_refs: Vec<designcraft_doc::SpreadRef> = d.spread_refs().collect();
    for r in spread_refs {
        let Some(sp) = d.spread_mut(r) else { continue };
        let sibling_ids: Vec<designcraft_doc::PageId> = sp.pages.iter().map(|p| p.id).collect();
        for pg in &mut sp.pages {
            let pg_pair = valid_pair(pg.id);
            let old_pages = before_by_id.get(&pg.id).and_then(|old| by_spread.get(&old.spread));
            // Relayout and repagination already carried the vertical guides along (`Page::move_to`,
            // `Spread::relayout`); the rules below start from where they were in `before`. A page
            // guide went with its own page, a spread guide with the page it lay over.
            let carried = before_by_id.get(&pg.id).map_or(0.0, |old| pg.x - old.bounds.x0);
            // The original indices still identify the guides when repagination kept the
            // same pages together. If pages separated, the guides can have changed storage.
            let original_positions = before_by_id.get(&pg.id).filter(|old| {
                old.guide_positions.len() == pg.guides.len()
                    && old_pages.is_some_and(|pages| pages.len() == sibling_ids.len() && pages.iter().all(|page| sibling_ids.contains(&page.id)))
            });
            for (index, g) in pg.guides.iter_mut().enumerate() {
                let vertical = g.orientation == designcraft_doc::Orientation::Vertical;
                let was = if !vertical {
                    g.position
                } else if g.spread
                    && let Some(old) = original_positions
                {
                    old.guide_positions[index]
                } else if g.spread {
                    // The page it lay over is the one (this spread's pages, the storing page first)
                    // that, taken back by its own shift, still has the guide over it.
                    std::iter::once(pg.id)
                        .chain(sibling_ids.iter().copied().filter(|id| *id != pg.id))
                        .find_map(|id| {
                            let (o, n) = (before_by_id.get(&id)?, after_by_id.get(&id)?);
                            let w = g.position - (n.bounds.x0 - o.bounds.x0);
                            (page_for_x(old_pages?, w)?.id == id).then_some(w)
                        })
                        .unwrap_or(g.position - carried)
                } else {
                    g.position - carried
                };
                if !was.is_finite() {
                    continue;
                }
                let owner = if g.spread && vertical { old_pages.and_then(|pages| page_for_x(pages, was)).map(|p| p.id) } else { Some(pg.id) };
                if !locked_ok && (g.locked || g.layer.is_some_and(|l| locked_guide_layers.contains(&l))) {
                    if let Some((dx, dy)) = owner.and_then(page_shift) {
                        let next = was + if vertical { dx } else { dy };
                        if next.is_finite() {
                            g.position = next;
                        }
                    }
                    continue;
                }
                let pair = if g.spread && vertical { owner.and_then(valid_pair) } else { pg_pair };
                let Some((om, nm)) = pair else {
                    // A spread guide belongs to the page it was over, not the page that stores it:
                    // it goes where that page went, not where the storing page carried it.
                    if g.spread && vertical {
                        let next = was + owner.and_then(page_shift).map_or(0.0, |(dx, _)| dx);
                        if next.is_finite() {
                            g.position = next;
                        }
                    }
                    continue;
                };
                let next = match g.orientation {
                    designcraft_doc::Orientation::Vertical => nm.x0 + (nm.width() / om.width()) * (was - om.x0),
                    designcraft_doc::Orientation::Horizontal => nm.y0 + (nm.height() / om.height()) * (was - om.y0),
                };
                if next.is_finite() {
                    g.position = next;
                }
            }
        }
    }
}

fn collect_locked_stories(
    d: &designcraft_doc::Document,
    locked_layers: &[designcraft_doc::LayerId],
) -> std::collections::BTreeSet<designcraft_doc::StoryId> {
    let mut out = Vec::new();
    for r in d.spread_refs() {
        let Some(sp) = d.spread(r) else { continue };
        for it in &sp.items {
            collect_stories(it, StoryFilter::LockedOnly, false, locked_layers, 0, &mut out);
        }
    }
    for st in d.stories.values() {
        collect_story_anchored_stories(st, StoryFilter::LockedOnly, false, locked_layers, 0, &mut out);
    }
    out.into_iter().collect()
}

fn expand_anchored_stories(
    d: &designcraft_doc::Document,
    filter: StoryFilter,
    locked_layers: &[designcraft_doc::LayerId],
    locked_stories: &std::collections::BTreeSet<designcraft_doc::StoryId>,
    story_scales: &mut std::collections::BTreeMap<designcraft_doc::StoryId, f64>,
) {
    let mut queue: Vec<(designcraft_doc::StoryId, f64)> = story_scales.iter().map(|(&k, &v)| (k, v)).collect();
    let mut i = 0;
    while queue.len() <= d.stories.len()
        && let Some(&(sid, scale)) = queue.get(i)
    {
        i += 1;
        let Some(st) = d.story(sid) else { continue };
        let mut nested = Vec::new();
        collect_story_anchored_stories(st, filter, false, locked_layers, 0, &mut nested);
        for child_sid in nested {
            if !locked_stories.contains(&child_sid) && !story_scales.contains_key(&child_sid) {
                story_scales.insert(child_sid, scale);
                queue.push((child_sid, scale));
            }
        }
    }
}

/// How an item moves: `m` maps it from its page's old margin box to the new one, `shift` moves it
/// only as far as its page's origin (what locked group children follow).
#[derive(Clone, Copy)]
struct ItemMove {
    m: designcraft_geom::Affine,
    shift: designcraft_geom::Affine,
}

/// Transforms an item and any eligible nested group children in their own path spaces without
/// scaling group transforms, so text frames inside groups scale fonts only once. Locked children
/// (unless `locked_ok`) keep their size and their place on the page.
fn adjust_item(it: &mut designcraft_doc::Item, mv: ItemMove, locked_ok: bool, locked_layers: &[designcraft_doc::LayerId], depth: usize) {
    if depth >= MAX_ADJUST_DEPTH {
        return;
    }
    let to_inner = |a: designcraft_geom::Affine| it.xf.inverse() * a * it.xf;
    let inner = ItemMove { m: to_inner(mv.m), shift: to_inner(mv.shift) };
    it.path.transform(inner.m);
    if let Some(w) = &mut it.wrap.path {
        w.transform(inner.m);
    }
    let ib = it.inner_bounds();
    match &mut it.content {
        designcraft_doc::Content::Group { items } => {
            for child in items {
                if !locked_ok && (child.locked || locked_layers.contains(&child.layer)) {
                    if inner.shift != designcraft_geom::Affine::IDENTITY {
                        adjust_item(std::sync::Arc::make_mut(child), ItemMove { m: inner.shift, shift: inner.shift }, true, locked_layers, depth + 1);
                    }
                    continue;
                }
                adjust_item(std::sync::Arc::make_mut(child), inner, locked_ok, locked_layers, depth + 1);
            }
        }
        designcraft_doc::Content::Graphic(g) => {
            // Content keeps its size and moves its own origin with the frame; auto-fit refits.
            let origin = g.xf * designcraft_geom::Point::ZERO;
            g.xf = designcraft_geom::Affine::translate((inner.m * origin) - origin) * g.xf;
            if let Some(xf) = g.fitted(ib, g.auto_fit) {
                g.xf = xf;
            }
        }
        designcraft_doc::Content::Unassigned | designcraft_doc::Content::Text(_) => {}
    }
}

#[derive(Clone, Copy)]
enum StoryFilter {
    All,
    UnlockedOnly,
    LockedOnly,
}

/// Collects `(story, frame)` pairs from text frames and nested group children matching `filter`,
/// up to a bounded depth.
fn collect_story_frames(
    it: &designcraft_doc::Item,
    filter: StoryFilter,
    parent_locked: bool,
    locked_layers: &[designcraft_doc::LayerId],
    depth: usize,
    out: &mut Vec<(designcraft_doc::StoryId, designcraft_doc::ItemId)>,
) {
    if depth >= MAX_ADJUST_DEPTH {
        return;
    }
    let is_locked = parent_locked || it.locked || locked_layers.contains(&it.layer);
    if matches!(filter, StoryFilter::UnlockedOnly) && is_locked {
        return;
    }
    match &it.content {
        designcraft_doc::Content::Text(tf) => {
            let take = match filter {
                StoryFilter::All => true,
                StoryFilter::UnlockedOnly => !is_locked,
                StoryFilter::LockedOnly => is_locked,
            };
            if take {
                out.push((tf.story, it.id));
            }
        }
        designcraft_doc::Content::Group { items } => {
            for child in items {
                collect_story_frames(child, filter, is_locked, locked_layers, depth + 1, out);
            }
        }
        designcraft_doc::Content::Unassigned | designcraft_doc::Content::Graphic(_) => {}
    }
}

/// Collects story IDs from text frames and nested group children matching `filter`, up to a bounded depth.
fn collect_stories(
    it: &designcraft_doc::Item,
    filter: StoryFilter,
    parent_locked: bool,
    locked_layers: &[designcraft_doc::LayerId],
    depth: usize,
    out: &mut Vec<designcraft_doc::StoryId>,
) {
    let mut frames = Vec::new();
    collect_story_frames(it, filter, parent_locked, locked_layers, depth, &mut frames);
    out.extend(frames.into_iter().map(|(sid, _)| sid));
}

/// Collects story IDs referenced by anchored objects inside `st`, its footnotes, endnotes, and table cells.
fn collect_story_anchored_stories(
    st: &designcraft_doc::Story,
    filter: StoryFilter,
    parent_locked: bool,
    locked_layers: &[designcraft_doc::LayerId],
    depth: usize,
    out: &mut Vec<designcraft_doc::StoryId>,
) {
    if depth >= MAX_ADJUST_DEPTH {
        return;
    }
    for obj in &st.objects {
        collect_stories(&obj.item, filter, parent_locked, locked_layers, 0, out);
    }
    for n in st.notes.iter().chain(&st.endnotes) {
        collect_story_anchored_stories(&n.text, filter, parent_locked, locked_layers, depth + 1, out);
    }
    for t in st.tables.values() {
        for c in &t.cells {
            collect_story_anchored_stories(&c.text, filter, parent_locked, locked_layers, depth + 1, out);
        }
    }
}

/// What font scaling needs besides the scale itself.
struct FontScaling<'a> {
    styles: &'a designcraft_doc::Styles,
    limits: Option<(f64, f64)>,
    /// Locked anchored objects change too.
    locked_ok: bool,
    locked_layers: &'a [designcraft_doc::LayerId],
}

/// `cur` times `scale`, within the limits and the type size range. A size already outside the
/// limits is held, not pulled across them, so the text never moves against the direction of the
/// scale.
fn scaled_size(cur: f64, scale: f64, limits: Option<(f64, f64)>) -> f64 {
    let mut next = cur * scale;
    if let Some((min, max)) = limits {
        next = next.clamp(min.min(cur), max.max(cur));
    }
    next.clamp(designcraft_doc::MIN_TYPE_SIZE, designcraft_doc::MAX_TYPE_SIZE)
}

/// Gives `fmt` the scaled size of the text it formats over `base` (and its point leading scaled
/// alike), as a local size.
fn scale_format(fs: &FontScaling<'_>, base: &designcraft_doc::CharProps, fmt: &mut designcraft_doc::CharFormat, scale: f64) {
    let cp = fs.styles.resolve_char(base, fmt);
    let cur = cp.size;
    if !cur.is_finite() || cur <= 0.0 {
        return;
    }
    let next = scaled_size(cur, scale, fs.limits);
    fmt.over.size = Some(next);
    if let designcraft_doc::Leading::Points(lead) = cp.leading {
        let ratio = next / cur;
        if ratio.is_finite() && ratio > 0.0 {
            fmt.over.leading = Some(designcraft_doc::Leading::Points((lead * ratio).clamp(0.0, designcraft_doc::MAX_MEASURE)));
        }
    }
}

/// A paragraph as font scaling sees it: the bytes whose formats it scales, its resolved character
/// defaults, and the drop cap, nested and GREP styles over it that set a size or a leading.
struct ScaledPara {
    start: usize,
    end: usize,
    chars: designcraft_doc::CharProps,
    overlays: Vec<(std::ops::Range<usize>, String)>,
}

/// Scales resolved character font sizes (and explicit point leading) across a story, with the
/// character styles composition lays over its text (drop caps, nested and GREP styles) and its
/// list labels, and the anchored objects, tables and footnotes it holds. Endnotes are left to
/// the endnote frame (see [`adjust_layout_impl`]). `shown_in` is the paragraph format the text is
/// set in when that isn't its own (an endnote's, in the endnote frame).
fn scale_story_fonts(
    story: &mut designcraft_doc::Story,
    fs: &FontScaling<'_>,
    scale: f64,
    shown_in: Option<&designcraft_doc::ParaFormat>,
    depth: usize,
) {
    if depth >= 32 || !scale.is_finite() || scale <= 0.0 || (scale - 1.0).abs() < 1e-6 {
        return;
    }
    scale_story_text(story, fs, scale, shown_in);
    story.rev = story.rev.wrapping_add(1);
    for t in story.tables.values_mut() {
        let table = std::sync::Arc::make_mut(t);
        // The table's grid grows or shrinks with its text.
        for c in &mut table.columns {
            c.width = (c.width * scale).clamp(0.0, designcraft_doc::MAX_MEASURE);
        }
        for r in &mut table.rows {
            r.height = (r.height * scale).clamp(0.0, designcraft_doc::MAX_MEASURE);
        }
        for cell in &mut table.cells {
            scale_story_fonts(&mut cell.text, fs, scale, None, depth + 1);
        }
    }
    for n in &mut story.notes {
        scale_story_fonts(&mut std::sync::Arc::make_mut(n).text, fs, scale, None, depth + 1);
    }
    // Anchored objects scale from their top-left corner with the text they sit in; their own
    // stories are scaled as stories of their own (`expand_anchored_stories`).
    let m = designcraft_geom::Affine::scale(scale);
    for obj in &mut story.objects {
        let it = &obj.item;
        if !fs.locked_ok && (it.locked || fs.locked_layers.contains(&it.layer)) {
            continue;
        }
        let obj = std::sync::Arc::make_mut(obj);
        adjust_item(&mut obj.item, ItemMove { m, shift: designcraft_geom::Affine::IDENTITY }, fs.locked_ok, fs.locked_layers, 0);
    }
}

/// The character runs and list paragraphs of [`scale_story_fonts`].
fn scale_story_text(story: &mut designcraft_doc::Story, fs: &FontScaling<'_>, scale: f64, shown_in: Option<&designcraft_doc::ParaFormat>) {
    let styles = fs.styles;
    let no_para = designcraft_doc::ParaFormat::default();
    let para_format = |story: &designcraft_doc::Story, pi: usize| shown_in.or_else(|| story.paras.get(pi)).unwrap_or(&no_para).clone();
    if story.text.is_empty() {
        let (_, para_chars) = styles.resolve_para(&para_format(story, 0));
        if let Some(run) = story.chars.first_mut() {
            scale_format(fs, &para_chars, &mut run.format, scale);
        }
        return;
    }
    let len = story.text.len();
    let ranges = story.para_ranges();
    // A story that ends in a return ends in an empty paragraph, which has no text of its own: new
    // typing there takes the format of that last return, so the return is scaled as that
    // paragraph's text rather than as the end of the one before it.
    let trailing_empty = ranges.len() > 1 && ranges.last().is_some_and(|r| r.is_empty());
    let mut list_paras = Vec::new();
    let paras: Vec<ScaledPara> = ranges
        .iter()
        .enumerate()
        .map(|(pi, r)| {
            let (pp, chars) = styles.resolve_para(&para_format(story, pi));
            if shown_in.is_none() && pp.list_type != designcraft_doc::ListType::None {
                list_paras.push((pi, chars.clone()));
            }
            let overlays = if r.is_empty() {
                Vec::new()
            } else {
                designcraft_compose::paragraph_style_overlays(&story.text, r.clone(), &pp, story.vertical)
                    .into_iter()
                    .filter(|(_, name)| {
                        let a = styles.char_style_attrs(name);
                        a.size.is_some() || a.leading.is_some()
                    })
                    .collect()
            };
            let last = pi + 1 == ranges.len();
            let start = if trailing_empty && last { r.start.saturating_sub(1) } else { r.start };
            let end = if trailing_empty && pi + 2 == ranges.len() { r.end } else { (r.end + 1).min(len) };
            ScaledPara { start, end, chars, overlays }
        })
        .collect();
    // One pass over the runs: each run is cut at paragraph ends (and where a size-setting style
    // starts or ends over it) and its pieces are scaled with their paragraph's resolved character
    // defaults, so the cost stays linear in the story.
    let mut out: Vec<designcraft_doc::CharRun> = Vec::with_capacity(story.chars.len());
    let (mut start, mut pi) = (0, 0);
    for run in std::mem::take(&mut story.chars) {
        let end = start + run.len;
        if run.len == 0 {
            push_run(&mut out, 0, run.format);
            continue;
        }
        let mut pos = start;
        while pos < end {
            while pi < paras.len() && paras[pi].end <= pos {
                pi += 1;
            }
            match paras.get(pi) {
                Some(p) if p.start <= pos => {
                    let seg_end = end.min(p.end);
                    scale_piece(fs, p, pos..seg_end, &run.format, scale, &mut out);
                    pos = seg_end;
                }
                Some(p) => {
                    let seg_end = end.min(p.start);
                    push_run(&mut out, seg_end - pos, run.format.clone());
                    pos = seg_end;
                }
                None => {
                    push_run(&mut out, end - pos, run.format.clone());
                    pos = end;
                }
            }
        }
        start = end;
    }
    story.chars = out;
    // A list's bullet or number is set in its paragraph's character defaults (under the label's
    // character style), not in the text's own sizes: the paragraph takes the scaled size.
    for (pi, chars) in list_paras {
        let Some(pf) = story.paras.get_mut(pi) else { continue };
        if !chars.size.is_finite() || chars.size <= 0.0 {
            continue;
        }
        let next = scaled_size(chars.size, scale, fs.limits);
        pf.chars.size = Some(next);
        if let designcraft_doc::Leading::Points(lead) = chars.leading {
            let ratio = next / chars.size;
            if ratio.is_finite() && ratio > 0.0 {
                pf.chars.leading = Some(designcraft_doc::Leading::Points((lead * ratio).clamp(0.0, designcraft_doc::MAX_MEASURE)));
            }
        }
    }
}

/// Scales the run piece `range` of paragraph `p`, cut where the styles over it change; each part
/// is resolved over those styles, as composition resolves it, and keeps the size they give it.
fn scale_piece(
    fs: &FontScaling<'_>,
    p: &ScaledPara,
    range: std::ops::Range<usize>,
    format: &designcraft_doc::CharFormat,
    scale: f64,
    out: &mut Vec<designcraft_doc::CharRun>,
) {
    if p.overlays.is_empty() {
        let mut f = format.clone();
        scale_format(fs, &p.chars, &mut f, scale);
        push_run(out, range.end - range.start, f);
        return;
    }
    let mut cuts: Vec<usize> = p.overlays.iter().flat_map(|(r, _)| [r.start, r.end]).filter(|&x| x > range.start && x < range.end).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut at = range.start;
    for to in cuts.into_iter().chain(std::iter::once(range.end)) {
        let base = p.overlays.iter().filter(|(r, _)| r.start <= at && at < r.end).fold(p.chars.clone(), |cp, (_, name)| {
            fs.styles.resolve_char(&cp, &designcraft_doc::CharFormat { style: name.clone(), over: Default::default() })
        });
        let mut f = format.clone();
        scale_format(fs, &base, &mut f, scale);
        push_run(out, to - at, f);
        at = to;
    }
}

/// Appends a run, merging it into the previous one when their formats are equal.
fn push_run(out: &mut Vec<designcraft_doc::CharRun>, len: usize, format: designcraft_doc::CharFormat) {
    match out.last_mut() {
        Some(last) if last.format == format => last.len += len,
        _ => out.push(designcraft_doc::CharRun { len, format }),
    }
}

/// Horizontal distance from `x` to a rect (0 inside).
fn dist(r: designcraft_geom::Rect, x: f64) -> f64 {
    if x < r.x0 {
        r.x0 - x
    } else if x > r.x1 {
        x - r.x1
    } else {
        0.0
    }
}

/// Apply the `margins`, `columns` and `gutter` params of `layout.marginsAndColumns` to one page.
pub(super) fn set_margins_columns(pg: &mut designcraft_doc::Page, p: &Value) {
    let width_before = pg.margin_rect().width();
    match p.get("margins") {
        Some(Value::Number(n)) => pg.margins = Margins::uniform(n.as_f64().unwrap_or(36.0)),
        Some(v @ Value::Object(_)) => {
            if let Ok(m) = serde_json::from_value(v.clone()) {
                pg.margins = m;
            }
        }
        _ => {}
    }
    scale_columns(pg, width_before);
    // A new count or gutter re-divides the columns evenly: dragged column positions are what
    // the new value replaces. The dialog always sends both, so an unchanged value keeps them.
    if let Some(c) = p.get("columns").and_then(Value::as_u64) {
        let c = u32::try_from(c).unwrap_or(u32::MAX).clamp(1, 216);
        if c != pg.columns.count {
            pg.columns.count = c;
            pg.columns.positions = None;
        }
    }
    if let Some(g) = p.get("gutter").and_then(Value::as_f64).filter(|g| g.is_finite()) {
        let g = g.max(0.0);
        if (g - pg.columns.gutter).abs() > GUTTER_TOLERANCE {
            pg.columns.gutter = g;
            pg.columns.positions = None;
        }
    }
}

/// Dragged column positions are measured across the margin box. When the box was
/// `width_before` wide and now has another width, they scale with it, as InDesign's do; a set
/// that doesn't scale into a valid one goes back to the even split rather than stay hidden.
pub(super) fn scale_columns(pg: &mut designcraft_doc::Page, width_before: f64) {
    let width = pg.margin_rect().width();
    if (width - width_before).abs() <= GUTTER_TOLERANCE {
        return;
    }
    let Some(positions) = pg.columns.positions.as_mut() else { return };
    let factor = width / width_before;
    if factor.is_finite() && factor > 0.0 {
        positions.iter_mut().for_each(|p| *p *= factor);
        // The ends sit exactly on the margins whatever the rounding.
        if let Some(first) = positions.first_mut() {
            *first = 0.0;
        }
        if let Some(last) = positions.last_mut() {
            *last = width;
        }
    }
    if pg.columns.valid_positions(width).is_none() {
        pg.columns.positions = None;
    }
}

/// Gives `pg` the page width `width`, scaling its dragged columns with the margin box.
pub(super) fn set_page_width(pg: &mut designcraft_doc::Page, width: f64) {
    let before = pg.margin_rect().width();
    pg.width = width;
    scale_columns(pg, before);
}

/// How far a gutter may differ from the page's and still count as unchanged, in points. The
/// dialog shows the gutter in the ruler unit, rounded (inches to four decimals: up to 0.0036 pt
/// off), so an OK that leaves the field alone sends back a slightly different number.
const GUTTER_TOLERANCE: f64 = 0.01;

/// Column guides can be dragged: a document is open and View › Grids & Guides › Lock Column
/// Guides is off.
pub(super) fn column_guides_unlocked(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    match s.active() {
        Some(st) if st.doc.settings.column_guides_locked => Err("column guides are locked (View › Grids & Guides › Lock Column Guides)".into()),
        _ => Ok(()),
    }
}

/// A column guide dragged with the Selection tool: gutter `gutter` of a page moves to `position`.
pub(super) fn move_column_guide(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layout.moveColumnGuide";
    let index = |key: &str| -> Result<usize> {
        let v = p.get(key).ok_or_else(|| bad(CMD, format!("missing `{key}`")))?;
        v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(CMD, format!("`{key}` must be a non-negative integer")))
    };
    let (page, gutter) = (index("page")?, index("gutter")?);
    let position =
        p.get("position").and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or_else(|| bad(CMD, "`position` must be a finite number"))?;
    let r = match p.get("parent") {
        None | Some(Value::Null) => crate::cmd::spread_param(p, CMD)?,
        Some(v) => designcraft_doc::SpreadRef::Parent(parent_spread_index(&s.doc()?.doc, v).ok_or_else(|| bad(CMD, "no such parent"))?),
    };
    s.edit(|d, _| {
        if d.settings.column_guides_locked {
            return Err(bad(CMD, "column guides are locked"));
        }
        let pg = d.spread_mut(r).ok_or_else(|| bad(CMD, "no such spread"))?.pages.get_mut(page).ok_or_else(|| bad(CMD, "no such page"))?;
        let m = pg.margin_rect();
        let count = pg.columns.count;
        if gutter.checked_add(1).is_none_or(|g| g >= count as usize) {
            return Err(bad(CMD, format!("the page has {} gutters", count.saturating_sub(1))));
        }
        let positions =
            pg.columns.with_gutter_moved(m.width(), gutter, position - m.x0).ok_or_else(|| bad(CMD, "the columns cannot take that position"))?;
        let left = positions.get(gutter * 2 + 1).map_or(position, |v| m.x0 + v);
        pg.columns.positions = Some(positions.clone());
        match r {
            designcraft_doc::SpreadRef::Doc(_) => pg.local_margins = true,
            designcraft_doc::SpreadRef::Parent(_) => d.sync_parent_margins(),
        }
        Ok(json!({"positions": positions, "left": left}))
    })
}

#[cfg(test)]
mod adjust_tests {
    use designcraft_doc::Margins;
    use serde_json::json;

    use crate::Session;

    #[test]
    fn adjust_layout_follows_the_new_page_size_and_margins() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        // Letter, 36 pt margins: a frame filling the left half of the margin box.
        let id = s.execute("frame.create", &json!({"rect": [36, 36, 306, 756]})).unwrap()["id"].as_u64().unwrap();
        s.execute("layout.documentSetup", &json!({"width": 1224, "adjustLayout": true})).unwrap();
        let b = s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();
        assert!((b.x0 - 36.0).abs() < 1e-6 && (b.x1 - 612.0).abs() < 1e-6, "half of the wider margin box: {b:?}");
        s.execute("layout.marginsAndColumns", &json!({"margins": 72, "adjustLayout": true})).unwrap();
        let b = s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();
        assert!((b.x0 - 72.0).abs() < 1e-6 && (b.y0 - 72.0).abs() < 1e-6 && (b.y1 - 720.0).abs() < 1e-6, "{b:?}");
        // Without the option objects stay put.
        s.execute("layout.marginsAndColumns", &json!({"margins": 36})).unwrap();
        let b2 = s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();
        assert_eq!(b, b2);
    }

    #[test]
    fn parent_margins_change_the_parent_and_follow_unoverridden_pages() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
        // Page 3 has its own margins (an override); pages 1 and 2 still follow the parent.
        s.execute("layout.marginsAndColumns", &json!({"pages": [2], "margins": 100})).unwrap();
        let parent_before = s.doc().unwrap().doc.parents[0].pages[0].margins;
        assert_eq!(parent_before, Margins::uniform(36.0));
        s.execute("layout.marginsAndColumns", &json!({"parent": 0, "margins": 60, "columns": 2})).unwrap();
        let d = &s.doc().unwrap().doc;
        // The parent page itself changed (this is what was drawn on screen).
        assert_eq!(d.parents[0].pages[0].margins, Margins::uniform(60.0));
        assert_eq!(d.parents[0].pages[0].columns.count, 2);
        // Pages without their own margins follow; the page given its own keeps them.
        assert_eq!(d.page(0).unwrap().margins, Margins::uniform(60.0));
        assert_eq!(d.page(1).unwrap().margins, Margins::uniform(60.0));
        assert_eq!(d.page(2).unwrap().margins, Margins::uniform(100.0));
        // An unknown parent is an error, not a silent no-op.
        assert!(s.execute("layout.marginsAndColumns", &json!({"parent": 9, "margins": 10})).is_err());
    }

    /// Margins and Columns re-divides the columns: a new count or gutter replaces column guides
    /// that were dragged (an imported Custom columns page), rather than being ignored by them.
    #[test]
    fn a_new_column_count_replaces_dragged_column_positions() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        // There is no command for dragging a column guide yet, so set what an import would leave.
        let drag = |s: &mut Session| {
            s.edit(|d, _| {
                let pg = &mut std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0];
                pg.columns = designcraft_doc::Columns { count: 2, gutter: 12.0, positions: Some(vec![0.0, 100.0, 130.0, 540.0]) };
                Ok(())
            })
            .unwrap();
        };

        drag(&mut s);
        let dragged = s.doc().unwrap().doc.page(0).unwrap().column_rects();
        assert_eq!(dragged.len(), 2);
        assert!((dragged[0].x1 - dragged[0].x0 - 100.0).abs() < 1e-6, "the dragged gutter is in use: {dragged:?}");

        // A new count: evenly divided again, and the stale positions are gone.
        s.execute("layout.marginsAndColumns", &json!({"columns": 3})).unwrap();
        let pg = s.doc().unwrap().doc.page(0).unwrap().clone();
        assert_eq!((pg.columns.count, pg.columns.positions.clone()), (3, None));
        assert_eq!(pg.column_rects().len(), 3);

        // So does a new gutter on its own.
        drag(&mut s);
        s.execute("layout.marginsAndColumns", &json!({"gutter": 24})).unwrap();
        let pg = s.doc().unwrap().doc.page(0).unwrap().clone();
        assert_eq!(pg.columns.positions, None);
        assert!((pg.column_rects()[1].x0 - pg.column_rects()[0].x1 - 24.0).abs() < 1e-6);

        // Margins that keep the margin box's width leave them alone; a new width scales them.
        drag(&mut s);
        s.execute("layout.marginsAndColumns", &json!({"margins": {"top": 72, "bottom": 72, "inside": 36, "outside": 36}})).unwrap();
        assert_eq!(s.doc().unwrap().doc.page(0).unwrap().columns.positions, Some(vec![0.0, 100.0, 130.0, 540.0]));
        s.execute("layout.marginsAndColumns", &json!({"margins": 72})).unwrap();
        assert_scaled(s.doc().unwrap().doc.page(0).unwrap().columns.positions.clone(), 468.0);
    }

    /// The params the Margins and Columns dialog sends on OK: every margin, the count and the
    /// gutter, whether or not the user changed them.
    fn dialog_params(margin: f64, columns: u32, gutter: f64) -> serde_json::Value {
        json!({"margins": {"top": margin, "bottom": margin, "inside": margin, "outside": margin},
            "columns": columns, "gutter": gutter, "adjustLayout": false})
    }

    const DRAGGED: [f64; 4] = [0.0, 100.0, 130.0, 540.0];

    fn dragged() -> designcraft_doc::Columns {
        designcraft_doc::Columns { count: 2, gutter: 12.0, positions: Some(DRAGGED.to_vec()) }
    }

    /// `positions` are [`DRAGGED`] scaled from its 540 pt margin box to one `width` wide.
    #[track_caller]
    fn assert_scaled(positions: Option<Vec<f64>>, width: f64) {
        let want: Vec<f64> = DRAGGED.iter().map(|p| p * width / 540.0).collect();
        let got = positions.unwrap_or_default();
        assert!(got.len() == want.len() && got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1e-6), "{got:?} ≠ {want:?}");
    }

    /// An OK in the dialog keeps dragged columns unless the count or gutter it sends differs.
    #[test]
    fn the_dialog_keeps_dragged_columns_unless_the_count_or_gutter_changes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let drag = |s: &mut Session| {
            s.edit(|d, _| {
                std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].columns = dragged();
                Ok(())
            })
            .unwrap();
        };
        let positions = |s: &Session| s.doc().unwrap().doc.page(0).unwrap().columns.positions.clone();

        // The same count and gutter (the gutter as an inch field rounds it) keep them in use.
        drag(&mut s);
        s.execute("layout.marginsAndColumns", &dialog_params(36.0, 2, 12.0)).unwrap();
        assert_eq!(positions(&s), Some(DRAGGED.to_vec()));
        s.execute("layout.marginsAndColumns", &dialog_params(36.0, 2, 0.1667 * 72.0)).unwrap();
        assert_eq!(positions(&s), Some(DRAGGED.to_vec()));
        let rects = s.doc().unwrap().doc.page(0).unwrap().column_rects();
        assert!((rects[0].x1 - rects[0].x0 - 100.0).abs() < 1e-6, "the dragged columns are in use: {rects:?}");

        // Top and bottom margins leave the margin box's width alone, and the columns with it.
        let mut taller = dialog_params(36.0, 2, 12.0);
        taller["margins"]["top"] = json!(72.0);
        taller["margins"]["bottom"] = json!(72.0);
        s.execute("layout.marginsAndColumns", &taller).unwrap();
        assert_eq!(positions(&s), Some(DRAGGED.to_vec()));

        // A new width scales them with the margin box, and the old width scales them back.
        s.execute("layout.marginsAndColumns", &dialog_params(72.0, 2, 12.0)).unwrap();
        assert_scaled(positions(&s), 468.0);
        let rects = s.doc().unwrap().doc.page(0).unwrap().column_rects();
        assert!((rects[0].x1 - rects[0].x0 - 100.0 * 468.0 / 540.0).abs() < 1e-6, "the scaled columns are in use: {rects:?}");
        s.execute("layout.marginsAndColumns", &dialog_params(36.0, 2, 12.0)).unwrap();
        assert_scaled(positions(&s), 540.0);

        // A new count resets them.
        drag(&mut s);
        s.execute("layout.marginsAndColumns", &dialog_params(36.0, 3, 12.0)).unwrap();
        let pg = s.doc().unwrap().doc.page(0).unwrap().clone();
        assert_eq!((pg.columns.count, pg.columns.positions), (3, None));

        // So does a new gutter.
        drag(&mut s);
        s.execute("layout.marginsAndColumns", &dialog_params(36.0, 2, 18.0)).unwrap();
        let pg = s.doc().unwrap().doc.page(0).unwrap().clone();
        assert_eq!((pg.columns.gutter, pg.columns.positions), (18.0, None));
    }

    /// A page of another width (Page Size, Document Setup) scales its dragged columns.
    #[test]
    fn a_new_page_width_scales_dragged_columns() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let drag = |s: &mut Session| {
            s.edit(|d, _| {
                // A dragged page's columns are its own (`local_margins`), as the drag will make them.
                let pg = &mut std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0];
                pg.columns = dragged();
                pg.local_margins = true;
                Ok(())
            })
            .unwrap();
        };
        let positions = |s: &Session| s.doc().unwrap().doc.page(0).unwrap().columns.positions.clone();

        drag(&mut s);
        s.execute("layout.pageSize", &json!({"pages": [1], "height": 900})).unwrap();
        assert_eq!(positions(&s), Some(DRAGGED.to_vec()), "a new height keeps them");
        s.execute("layout.pageSize", &json!({"pages": [1], "width": 700})).unwrap();
        assert_scaled(positions(&s), 628.0);
        s.execute("layout.pageSize", &json!({"pages": [1], "width": 612})).unwrap();
        assert_scaled(positions(&s), 540.0);

        drag(&mut s);
        s.execute("layout.documentSetup", &json!({"width": 700})).unwrap();
        assert_scaled(positions(&s), 628.0);
    }

    /// Parent pages follow the same rule, and the document pages that follow them see it.
    #[test]
    fn the_dialog_keeps_a_parents_dragged_columns_unless_the_count_or_gutter_changes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let drag = |s: &mut Session| {
            s.edit(|d, _| {
                std::sync::Arc::make_mut(&mut d.parents[0]).pages[0].columns = dragged();
                d.sync_parent_margins();
                Ok(())
            })
            .unwrap();
        };
        let positions = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            (d.parents[0].pages[0].columns.positions.clone(), d.page(0).unwrap().columns.positions.clone())
        };
        let on_parent = |m: f64, c: u32, g: f64| {
            let mut p = dialog_params(m, c, g);
            p["parent"] = json!(0);
            p
        };

        drag(&mut s);
        assert_eq!(positions(&s), (Some(DRAGGED.to_vec()), Some(DRAGGED.to_vec())));
        s.execute("layout.marginsAndColumns", &on_parent(36.0, 2, 12.0)).unwrap();
        assert_eq!(positions(&s), (Some(DRAGGED.to_vec()), Some(DRAGGED.to_vec())));
        s.execute("layout.marginsAndColumns", &on_parent(48.0, 2, 12.0)).unwrap();
        let (parent, follower) = positions(&s);
        assert_scaled(parent, 516.0);
        assert_scaled(follower, 516.0);

        drag(&mut s);
        s.execute("layout.marginsAndColumns", &on_parent(36.0, 3, 12.0)).unwrap();
        assert_eq!(positions(&s), (None, None));

        drag(&mut s);
        s.execute("layout.marginsAndColumns", &on_parent(36.0, 2, 24.0)).unwrap();
        assert_eq!(positions(&s), (None, None));
    }

    #[test]
    fn adjust_layout_command_scales_margins_fonts_and_respects_limits_and_locks() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        let tf = s.execute("frame.create", &json!({"rect": [36, 36, 576, 756], "content": "text", "text": "Heading\nBody"})).unwrap();
        let tf_id = designcraft_doc::ItemId(tf["id"].as_u64().unwrap());
        let sid = designcraft_doc::StoryId(tf["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 7})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 24.0, "leading": {"kind": "points", "value": 30.0}}})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 8, "focus": 12})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 12.0}})).unwrap();

        let locked = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap();
        let locked_id = designcraft_doc::ItemId(locked["id"].as_u64().unwrap());
        s.execute("object.lock", &json!({"ids": [locked_id.0]})).unwrap();

        s.execute(
            "layout.adjust",
            &json!({
                "width": 1224,
                "height": 1584,
                "autoAdjustMargins": true,
                "adjustFontSize": true,
                "fontSizeLimits": true,
                "minFontSize": 10,
                "maxFontSize": 36,
                "adjustLockedContent": false
            }),
        )
        .unwrap();

        let d = &s.doc().unwrap().doc;
        let pg = d.page(0).unwrap();
        assert_eq!(pg.margins, Margins::uniform(72.0));
        let tb = d.item(tf_id).unwrap().bounds();
        assert!(
            (tb.x0 - 72.0).abs() < 1e-6 && (tb.y0 - 72.0).abs() < 1e-6 && (tb.x1 - 1152.0).abs() < 1e-6 && (tb.y1 - 1512.0).abs() < 1e-6,
            "{tb:?}"
        );
        let st = d.story(sid).unwrap();
        let head = st.char_format_of(0);
        let body = st.char_format_of(8);
        assert_eq!(head.over.size, Some(36.0), "24 * 2 clamped to maxFontSize 36");
        assert_eq!(head.over.leading, Some(designcraft_doc::Leading::Points(45.0)), "30 * (36 / 24)");
        assert_eq!(body.over.size, Some(24.0), "12 * 2 within 10..=36");
        let lb = d.item(locked_id).unwrap().bounds();
        assert!((lb.x0 - 100.0).abs() < 1e-6 && (lb.x1 - 200.0).abs() < 1e-6, "locked frame stays put: {lb:?}");

        s.execute("layout.adjust", &json!({"width": 2448, "height": 3168, "autoAdjustMargins": true, "adjustLockedContent": true})).unwrap();
        let lb2 = s.doc().unwrap().doc.item(locked_id).unwrap().bounds();
        assert!((lb2.x0 - 200.0).abs() < 1e-6 && (lb2.y0 - 200.0).abs() < 1e-6 && (lb2.x1 - 400.0).abs() < 1e-6, "{lb2:?}");

        assert!(s.execute("layout.adjust", &json!({"minFontSize": 24, "maxFontSize": 12})).is_err());
        assert!(s.execute("layout.adjust", &json!({"width": 0})).is_err());
        // Collapsing margins must be rejected without mutating the document.
        assert!(s.execute("layout.adjust", &json!({"width": 306, "margins": 200})).is_err());
        assert_eq!(s.doc().unwrap().doc.settings.page_width, 2448.0);
    }

    #[test]
    fn adjust_layout_avoids_double_scaling_groups_and_facing_spread_items() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 612, "height": 792, "margins": 36})).unwrap();
        // Grouped text frame on page 1 (spread 0): scales font once and keeps transforms unscaled.
        let tf = s.execute("frame.create", &json!({"spread": 0, "rect": [36, 36, 300, 300], "content": "text", "text": "Group"})).unwrap();
        let tf_id = tf["id"].as_u64().unwrap();
        let sid = designcraft_doc::StoryId(tf["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 5})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 20.0}})).unwrap();
        let bx = s.execute("frame.create", &json!({"spread": 0, "rect": [300, 36, 576, 300]})).unwrap()["id"].as_u64().unwrap();
        let gid = designcraft_doc::ItemId(s.execute("object.group", &json!({"ids": [tf_id, bx]})).unwrap()["id"].as_u64().unwrap());

        // Left-page frame on facing spread 1 whose doubled centre (882) falls in the old right page (648..1188).
        let left_id =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 1, "rect": [306, 36, 576, 756]})).unwrap()["id"].as_u64().unwrap());

        s.execute("layout.adjust", &json!({"width": 1224, "height": 1584, "autoAdjustMargins": true, "adjustFontSize": true})).unwrap();

        let d = &s.doc().unwrap().doc;
        let grp = d.item(gid).unwrap();
        assert_eq!(grp.xf, designcraft_geom::Affine::IDENTITY, "group transform stays unscaled");
        assert_eq!(grp.children()[0].xf, designcraft_geom::Affine::IDENTITY, "child text transform stays unscaled");
        let gb = grp.bounds();
        assert!(
            (gb.x0 - 72.0).abs() < 1e-6 && (gb.y0 - 72.0).abs() < 1e-6 && (gb.x1 - 1152.0).abs() < 1e-6 && (gb.y1 - 600.0).abs() < 1e-6,
            "{gb:?}"
        );
        assert_eq!(d.story(sid).unwrap().char_format_of(0).over.size, Some(40.0), "grouped story scales once (20 * 2)");

        let lb = d.item(left_id).unwrap().bounds();
        assert!(
            (lb.x0 - 612.0).abs() < 1e-6 && (lb.y0 - 72.0).abs() < 1e-6 && (lb.x1 - 1152.0).abs() < 1e-6 && (lb.y1 - 1512.0).abs() < 1e-6,
            "left-page frame is transformed only once across a facing spread: {lb:?}"
        );
    }

    #[test]
    fn adjust_layout_skips_locked_group_children_and_shifts_graphic_by_own_origin() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();

        let u_tf = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Free"})).unwrap();
        let u_id = designcraft_doc::ItemId(u_tf["id"].as_u64().unwrap());
        let u_sid = designcraft_doc::StoryId(u_tf["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": u_sid.0, "anchor": 0, "focus": 4})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 20.0}})).unwrap();

        let l_tf = s.execute("frame.create", &json!({"rect": [36, 350, 300, 500], "content": "text", "text": "Lock"})).unwrap();
        let l_id = designcraft_doc::ItemId(l_tf["id"].as_u64().unwrap());
        let l_sid = designcraft_doc::StoryId(l_tf["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": l_sid.0, "anchor": 0, "focus": 4})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 20.0}})).unwrap();

        s.execute("object.group", &json!({"ids": [u_id.0, l_id.0]})).unwrap();
        s.edit(|d, _| {
            d.item_mut(l_id).unwrap().locked = true;
            Ok(())
        })
        .unwrap();

        let gf_id = designcraft_doc::ItemId(
            s.execute("frame.create", &json!({"rect": [100, 100, 200, 200], "content": "graphic"})).unwrap()["id"].as_u64().unwrap(),
        );
        s.edit(|d, _| {
            let graphic = designcraft_doc::Graphic {
                transparency: Default::default(),
                layer_options: None,
                asset: designcraft_doc::AssetId(1),
                size: (40.0, 30.0),
                xf: designcraft_geom::Affine::translate((100.0, 100.0)),
                clip: None,
                auto_fit: designcraft_doc::Fitting::None,
                fit_align: 4,
                crop: [0.0; 4],
                wrap: Default::default(),
                fill: designcraft_doc::Fill::none(),
                color: None,
            };
            d.item_mut(gf_id).unwrap().content = designcraft_doc::Content::Graphic(graphic);
            Ok(())
        })
        .unwrap();

        s.execute("layout.adjust", &json!({"width": 1224, "height": 1584, "margins": 36, "adjustFontSize": true, "adjustLockedContent": false}))
            .unwrap();

        let d = &s.doc().unwrap().doc;
        let sx: f64 = 1152.0 / 540.0;
        let font_scale: f64 = ((1224.0_f64 / 612.0) * (1584.0_f64 / 792.0)).sqrt();
        let ub = d.item(u_id).unwrap().bounds();
        assert!((ub.x0 - 36.0).abs() < 1e-6 && (ub.x1 - (36.0 + sx * 264.0)).abs() < 1e-6, "unlocked child moves: {ub:?}");
        assert!((d.story(u_sid).unwrap().char_format_of(0).over.size.unwrap() - 20.0 * font_scale).abs() < 1e-6);

        let lb = d.item(l_id).unwrap().bounds();
        assert!(
            (lb.x0 - 36.0).abs() < 1e-6 && (lb.y0 - 350.0).abs() < 1e-6 && (lb.x1 - 300.0).abs() < 1e-6 && (lb.y1 - 500.0).abs() < 1e-6,
            "locked child stays put: {lb:?}"
        );
        assert_eq!(d.story(l_sid).unwrap().char_format_of(0).over.size, Some(20.0), "locked child story keeps font size");

        let gf = d.item(gf_id).unwrap();
        let fb = gf.bounds();
        let designcraft_doc::Content::Graphic(g) = &gf.content else { panic!("expected graphic") };
        let origin = g.xf * designcraft_geom::Point::ZERO;
        assert!((origin.x - fb.x0).abs() < 1e-6 && (origin.y - fb.y0).abs() < 1e-6, "graphic origin follows frame ({fb:?}), got {origin:?}");
        assert_eq!(&g.xf.as_coeffs()[..4], &[1.0, 0.0, 0.0, 1.0], "graphic stays unscaled");
    }

    #[test]
    fn adjust_layout_preserves_custom_page_margins_when_size_is_unchanged() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        s.execute("layout.pageSize", &json!({"pages": [1], "width": 1224})).unwrap();
        s.execute("layout.marginsAndColumns", &json!({"pages": [0], "margins": {"top": 36, "bottom": 36, "inside": 400, "outside": 100}})).unwrap();

        s.execute("layout.adjust", &json!({"width": 612, "height": 792, "autoAdjustMargins": true})).unwrap();
        assert_eq!(s.doc().unwrap().doc.page(0).unwrap().margins.inside, 400.0);
    }

    #[test]
    fn adjust_layout_retains_right_page_assignment_when_facing_spread_resizes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 612, "height": 792, "margins": 36})).unwrap();
        let right_id =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 1, "rect": [648, 100, 748, 200]})).unwrap()["id"].as_u64().unwrap());

        s.execute("layout.adjust", &json!({"width": 306, "height": 792, "margins": 36})).unwrap();
        let b1 = s.doc().unwrap().doc.item(right_id).unwrap().bounds();
        let sx_down = 234.0 / 540.0;
        assert!(
            (b1.x0 - 342.0).abs() < 1e-6 && (b1.x1 - (342.0 + 100.0 * sx_down)).abs() < 1e-6,
            "right-page frame retains right-page transform when shrunk: {b1:?}"
        );

        s.execute("layout.adjust", &json!({"width": 1224, "height": 792, "margins": 36})).unwrap();
        let b2 = s.doc().unwrap().doc.item(right_id).unwrap().bounds();
        let sx_up = 1152.0 / 540.0;
        assert!(
            (b2.x0 - 1260.0).abs() < 1e-6 && (b2.x1 - (1260.0 + 100.0 * sx_up)).abs() < 1e-6,
            "right-page frame retains right-page transform when widened: {b2:?}"
        );
    }

    #[test]
    fn adjust_layout_skips_font_scaling_for_story_shared_with_locked_frame() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();

        let a = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Shared"})).unwrap();
        let b = s.execute("frame.create", &json!({"rect": [36, 300, 300, 500], "content": "text", "text": ""})).unwrap();
        let (a_id, b_id) = (designcraft_doc::ItemId(a["id"].as_u64().unwrap()), designcraft_doc::ItemId(b["id"].as_u64().unwrap()));
        let sid = designcraft_doc::StoryId(a["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 6})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 20.0}})).unwrap();
        s.execute("text.thread", &json!({"from": a_id.0, "to": b_id.0})).unwrap();

        let dummy = s.execute("frame.create", &json!({"rect": [400, 300, 500, 400]})).unwrap();
        s.execute("object.group", &json!({"ids": [b_id.0, dummy["id"].as_u64().unwrap()]})).unwrap();
        s.edit(|d, _| {
            d.item_mut(b_id).unwrap().locked = true;
            Ok(())
        })
        .unwrap();

        s.execute("layout.adjust", &json!({"width": 1224, "height": 1584, "margins": 36, "adjustFontSize": true, "adjustLockedContent": false}))
            .unwrap();

        let d = &s.doc().unwrap().doc;
        assert!(d.item(a_id).unwrap().bounds().x1 > 300.0, "unlocked frame still resizes");
        assert_eq!(d.item(b_id).unwrap().bounds().x1, 300.0, "locked child frame stays put");
        assert_eq!(d.story(sid).unwrap().char_format_of(0).over.size, Some(20.0), "shared story keeps its font size");
    }

    #[test]
    fn adjust_layout_preserves_valid_asymmetric_margins_at_scale_one() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        s.execute("layout.marginsAndColumns", &json!({"pages": [0], "margins": {"top": 36, "bottom": 36, "inside": 400, "outside": 100}})).unwrap();

        s.execute("layout.adjust", &json!({"width": 612, "height": 792, "autoAdjustMargins": true})).unwrap();

        let m = s.doc().unwrap().doc.page(0).unwrap().margins;
        assert_eq!((m.top, m.bottom, m.inside, m.outside), (36.0, 36.0, 400.0, 100.0));
    }

    #[test]
    fn adjust_layout_scales_each_page_margins_by_its_own_ratio() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        s.execute("layout.pageSize", &json!({"pages": [1], "width": 1224})).unwrap();
        s.execute("layout.marginsAndColumns", &json!({"pages": [0], "margins": 72})).unwrap();

        s.execute("layout.adjust", &json!({"width": 1224, "height": 792, "autoAdjustMargins": true})).unwrap();

        let d = &s.doc().unwrap().doc;
        let m0 = d.page(0).unwrap().margins;
        let m1 = d.page(1).unwrap().margins;
        assert_eq!((m0.top, m0.bottom, m0.inside, m0.outside), (72.0, 72.0, 72.0, 72.0));
        assert_eq!((m1.top, m1.bottom, m1.inside, m1.outside), (36.0, 36.0, 72.0, 72.0));
    }

    #[test]
    fn adjust_layout_moves_ruler_guides_on_facing_spread_and_respects_guide_locks() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 612, "height": 792, "margins": 36})).unwrap();

        s.execute("guide.add", &json!({"spread": 1, "page": 1, "orientation": "vertical", "position": 912})).unwrap();
        s.execute("guide.add", &json!({"spread": 1, "page": 1, "orientation": "horizontal", "position": 400})).unwrap();
        s.execute("guide.add", &json!({"spread": 1, "page": 1, "orientation": "vertical", "position": 800})).unwrap();
        s.execute("guide.add", &json!({"spread": 1, "orientation": "vertical", "position": 912, "spreadGuide": true})).unwrap();
        s.execute("guide.add", &json!({"spread": {"kind": "parent", "index": 0}, "page": 1, "orientation": "vertical", "position": 700})).unwrap();
        s.edit(|d, _| {
            std::sync::Arc::make_mut(&mut d.spreads[1]).pages[1].guides[2].locked = true;
            Ok(())
        })
        .unwrap();

        s.execute("layout.adjust", &json!({"width": 1224, "height": 1584, "autoAdjustMargins": true, "adjustLockedContent": false})).unwrap();

        let d = &s.doc().unwrap().doc;
        let right = &d.spreads[1].pages[1];
        assert!((right.guides[0].position - 1824.0).abs() < 1e-6, "right vertical guide moves: {:?}", right.guides[0]);
        assert!((right.guides[1].position - 800.0).abs() < 1e-6, "right horizontal guide moves: {:?}", right.guides[1]);
        // The right page moved from 612 to 1224: the locked guide keeps its 188 pt from the page's edge.
        assert!((right.guides[2].position - 1412.0).abs() < 1e-6, "locked guide keeps its place on its page: {:?}", right.guides[2]);
        assert!(
            (d.spreads[1].pages[0].guides[0].position - 1824.0).abs() < 1e-6,
            "spread vertical guide tracks its page across facing spread: {:?}",
            d.spreads[1].pages[0].guides[0]
        );
        assert!(
            (d.parents[0].pages[1].guides[0].position - 1400.0).abs() < 1e-6,
            "parent guide moves with parent page: {:?}",
            d.parents[0].pages[1].guides[0]
        );

        s.execute("layout.adjust", &json!({"width": 612, "height": 792, "autoAdjustMargins": true, "adjustLockedContent": true})).unwrap();
        let right2 = &s.doc().unwrap().doc.spreads[1].pages[1];
        assert!((right2.guides[0].position - 912.0).abs() < 1e-6);
        // From the margin box 1296..2376 to 648..1188.
        assert!((right2.guides[2].position - 706.0).abs() < 1e-6, "locked guide scales when adjustLockedContent is true: {:?}", right2.guides[2]);
    }

    #[test]
    fn adjust_layout_scales_fonts_by_page_size_not_margin_only_changes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();

        let styled = s.execute("frame.create", &json!({"rect": [36, 36, 576, 300], "content": "text", "text": "Styled"})).unwrap();
        let styled_id = designcraft_doc::ItemId(styled["id"].as_u64().unwrap());
        let styled_sid = designcraft_doc::StoryId(styled["story"].as_u64().unwrap());

        let explicit = s.execute("frame.create", &json!({"rect": [36, 360, 576, 756], "content": "text", "text": "Explicit"})).unwrap();
        let explicit_sid = designcraft_doc::StoryId(explicit["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": explicit_sid.0, "anchor": 0, "focus": 8})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 12.0}})).unwrap();

        // Margin-only edit: frames move/resize, fonts remain unchanged and style-driven text stays clean.
        s.execute("layout.adjust", &json!({"margins": 144, "adjustFontSize": true})).unwrap();
        let d = &s.doc().unwrap().doc;
        let sb = d.item(styled_id).unwrap().bounds();
        assert!((sb.x0 - 144.0).abs() < 1e-6 && (sb.x1 - 468.0).abs() < 1e-6, "frame follows new margins: {sb:?}");
        assert_eq!(d.story(styled_sid).unwrap().char_format_of(0).over.size, None, "style-driven text stays clean");
        assert_eq!(d.story(explicit_sid).unwrap().char_format_of(0).over.size, Some(12.0), "margin-only edit leaves type size unchanged");

        // Page-size doubling without auto-adjust margins scales fonts by exact 2.0, not the margin-box ratio.
        s.execute("layout.adjust", &json!({"width": 1224, "height": 1584, "margins": 36, "adjustFontSize": true})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.story(styled_sid).unwrap().char_format_of(0).over.size, Some(24.0));
        assert_eq!(d.story(explicit_sid).unwrap().char_format_of(0).over.size, Some(24.0));
    }

    #[test]
    fn adjust_layout_font_limits_never_reverse_the_direction_of_the_scale() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        let small = s.execute("frame.create", &json!({"rect": [36, 36, 576, 200], "content": "text", "text": "Small"})).unwrap();
        let small_sid = designcraft_doc::StoryId(small["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": small_sid.0, "anchor": 0, "focus": 5})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 5.0}})).unwrap();
        let big = s.execute("frame.create", &json!({"rect": [36, 300, 576, 500], "content": "text", "text": "Big"})).unwrap();
        let big_sid = designcraft_doc::StoryId(big["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": big_sid.0, "anchor": 0, "focus": 3})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 48.0}})).unwrap();

        // Halving the page: 5 pt text below the default minimum must not grow to 6 pt.
        s.execute("layout.adjust", &json!({"width": 306, "height": 396, "adjustFontSize": true, "maxFontSize": 36})).unwrap();
        let size = |s: &Session, sid| s.doc().unwrap().doc.story(sid).unwrap().char_format_of(0).over.size.unwrap();
        assert!(size(&s, small_sid) <= 5.0, "shrinking the page never enlarges text: {}", size(&s, small_sid));
        assert!(size(&s, big_sid) < 48.0, "48 pt text above the maximum still shrinks");

        // Doubling it back: 48 pt text above the maximum must not shrink.
        let before = size(&s, big_sid);
        s.execute("layout.adjust", &json!({"width": 612, "height": 792, "adjustFontSize": true, "maxFontSize": before - 1.0})).unwrap();
        assert!(size(&s, big_sid) >= before, "enlarging the page never shrinks text");
    }

    #[test]
    fn adjust_layout_scales_every_paragraph_of_a_long_story() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        let text = (0..300).map(|i| format!("Paragraph {i}")).collect::<Vec<_>>().join("\n");
        let f = s.execute("frame.create", &json!({"rect": [36, 36, 576, 756], "content": "text", "text": text})).unwrap();
        let sid = designcraft_doc::StoryId(f["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": text.len()})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 10.0}})).unwrap();

        s.execute("layout.adjust", &json!({"width": 1224, "height": 1584, "adjustFontSize": true})).unwrap();
        let st = s.doc().unwrap().doc.story(sid).unwrap().clone();
        st.check().unwrap();
        assert_eq!(st.chars.len(), 1, "equal formats merge back into one run");
        assert_eq!(st.char_format_of(0).over.size, Some(20.0));
        assert_eq!(st.char_format_of(st.text.len() - 1).over.size, Some(20.0));
    }

    #[test]
    fn adjust_layout_refuses_flags_and_bleed_it_cannot_read() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        for key in ["autoAdjustMargins", "adjustFontSize", "adjustLockedContent", "fontSizeLimits"] {
            assert!(s.execute("layout.adjust", &json!({"width": 612, "height": 792, key: "true"})).is_err(), "{key} takes true or false");
        }
        for bleed in [json!(-1), json!(721), json!([0, 0, 0, -3]), json!([0, 0, 0, 900])] {
            let before = s.doc().unwrap().doc.settings.bleed;
            assert!(s.execute("layout.adjust", &json!({"bleed": bleed})).is_err(), "{bleed} is out of range");
            assert_eq!(s.doc().unwrap().doc.settings.bleed, before);
        }
        s.execute("layout.adjust", &json!({"bleed": 720})).unwrap();
        // A lone limit that conflicts with the other's default says which one it was set against.
        let err = s.execute("layout.adjust", &json!({"width": 612, "maxFontSize": 5})).unwrap_err().to_string();
        assert!(err.contains("default minFontSize"), "{err}");
    }

    #[test]
    fn adjust_layout_scales_anchored_text_frame_stories() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        let host_res = s.execute("frame.create", &json!({"rect": [36, 36, 500, 500], "content": "text", "text": "Host  end"})).unwrap();
        let host = designcraft_doc::StoryId(host_res["story"].as_u64().unwrap());

        let (unlocked_sid, locked_sid) = s
            .edit(|d, _| {
                let layer = d.default_layer();
                let mut add_anchored = |pos: usize, txt: &str, locked: bool| -> designcraft_doc::Result<designcraft_doc::StoryId> {
                    let (fid, sid) = d.add_text_frame(
                        designcraft_doc::SpreadRef::Doc(0),
                        designcraft_geom::Rect::new(0.0, 0.0, 120.0, 30.0),
                        layer,
                        txt,
                        designcraft_doc::ParaFormat::default(),
                    )?;
                    let mut item = d.item(fid).ok_or(designcraft_doc::DocError::NoItem(fid))?.clone();
                    item.locked = locked;
                    d.spread_mut(designcraft_doc::SpreadRef::Doc(0)).ok_or(designcraft_doc::DocError::NoItem(fid))?.items.retain(|i| i.id != fid);
                    if let Some(st) = d.story_mut(sid) {
                        st.format_chars(0..txt.len(), |fmt| fmt.over.size = Some(14.0));
                    }
                    d.story_mut(host)
                        .ok_or(designcraft_doc::DocError::NoStory(host))?
                        .insert_object(pos, designcraft_doc::AnchoredObject::new(item, designcraft_doc::AnchorPosition::default()));
                    Ok(sid)
                };
                let l_sid = add_anchored(5, "Locked", true)?;
                let u_sid = add_anchored(5, "Free", false)?;
                Ok((u_sid, l_sid))
            })
            .unwrap();
        s.doc().unwrap().doc.check().unwrap();

        s.execute("layout.adjust", &json!({"width": 1224, "height": 1584, "margins": 36, "adjustFontSize": true, "adjustLockedContent": false}))
            .unwrap();

        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        assert_eq!(d.story(unlocked_sid).unwrap().char_format_of(0).over.size, Some(28.0), "anchored story scales by 2x");
        assert_eq!(d.story(locked_sid).unwrap().char_format_of(0).over.size, Some(14.0), "locked anchored frame keeps font size");
    }

    #[test]
    fn adjust_layout_ignores_sub_tolerance_dimension_noise_and_axis_isolation() {
        let mut s = Session::new();
        let a4_w = 595.2755905511812_f64;
        let a4_h = 841.8897637795276_f64;
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": a4_w, "height": a4_h, "margins": 36})).unwrap();
        s.execute("layout.pageSize", &json!({"pages": [1], "width": 1000.0})).unwrap();

        // Rounded back from picas display ("49p7.276"): within 1e-4 pt does not resize custom page 1.
        s.execute("layout.adjust", &json!({"width": 595.2756, "height": 841.8898, "bleed": 9})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.settings.bleed, [9.0; 4]);
        assert!((d.page(0).unwrap().width - 1000.0).abs() < 1e-6, "custom page 1 width stays 1000");
        assert!((d.page(1).unwrap().width - a4_w).abs() < 1e-9, "sub-tolerance width preserves exact A4");

        // Height-only adjustment leaves width-custom page 1 at width 1000 while updating height.
        s.execute("layout.adjust", &json!({"height": 900.0})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert!((d.page(0).unwrap().width - 1000.0).abs() < 1e-6, "height-only edit keeps custom page width");
        assert!((d.page(0).unwrap().height - 900.0).abs() < 1e-6);
        assert!((d.page(1).unwrap().height - 900.0).abs() < 1e-6);
    }

    #[test]
    fn margins_and_columns_adjust_layout_skips_locked_items_and_moves_guides() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        let free_id = designcraft_doc::ItemId(s.execute("frame.create", &json!({"rect": [36, 36, 306, 396]})).unwrap()["id"].as_u64().unwrap());
        let locked_id = designcraft_doc::ItemId(s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap());
        s.execute("object.lock", &json!({"ids": [locked_id.0]})).unwrap();
        s.execute("guide.add", &json!({"spread": 0, "page": 0, "orientation": "vertical", "position": 306})).unwrap();
        s.execute("guide.add", &json!({"spread": 0, "page": 0, "orientation": "horizontal", "position": 400})).unwrap();

        s.execute("layout.marginsAndColumns", &json!({"margins": {"top": 72, "bottom": 36, "inside": 72, "outside": 36}, "adjustLayout": true}))
            .unwrap();

        let d = &s.doc().unwrap().doc;
        let fb = d.item(free_id).unwrap().bounds();
        assert!((fb.x0 - 72.0).abs() < 1e-6 && (fb.y0 - 72.0).abs() < 1e-6, "unlocked item moves: {fb:?}");
        let lb = d.item(locked_id).unwrap().bounds();
        assert!((lb.x0 - 100.0).abs() < 1e-6 && (lb.x1 - 200.0).abs() < 1e-6, "locked item stays put: {lb:?}");
        let guides = &d.spreads[0].pages[0].guides;
        assert!((guides[0].position - 324.0).abs() < 1e-6, "vertical guide tracks margin box: {:?}", guides[0]);
        assert!((guides[1].position - 417.8).abs() < 1e-6, "horizontal guide tracks margin box: {:?}", guides[1]);
    }

    #[test]
    fn adjust_layout_uses_threaded_story_first_frame_page_ratio() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        // Page 1 is already 1224 pt wide (ratio 1.0 on width=1224); page 2 is 612 pt (ratio sqrt(2)).
        s.execute("layout.pageSize", &json!({"pages": [1], "width": 1224})).unwrap();

        // Story A threads forward from page 1 (ratio 1.0) onto page 2 (ratio sqrt(2)): must stay 20 pt.
        let a1 = s.execute("frame.create", &json!({"spread": 0, "rect": [36, 36, 300, 200], "content": "text", "text": "Forward"})).unwrap();
        let a2 = s.execute("frame.create", &json!({"spread": 1, "rect": [36, 36, 300, 200], "content": "text", "text": ""})).unwrap();
        let sid_a = designcraft_doc::StoryId(a1["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid_a.0, "anchor": 0, "focus": 7})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 20.0}})).unwrap();
        s.execute("text.thread", &json!({"from": a1["id"], "to": a2["id"]})).unwrap();

        // Story B threads backward from page 2 (ratio sqrt(2)) onto page 1 (ratio 1.0): must scale once by sqrt(2).
        let b1 = s.execute("frame.create", &json!({"spread": 1, "rect": [36, 300, 300, 500], "content": "text", "text": "Backward"})).unwrap();
        let b2 = s.execute("frame.create", &json!({"spread": 0, "rect": [36, 300, 300, 500], "content": "text", "text": ""})).unwrap();
        let sid_b = designcraft_doc::StoryId(b1["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid_b.0, "anchor": 0, "focus": 8})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 20.0}})).unwrap();
        s.execute("text.thread", &json!({"from": b1["id"], "to": b2["id"]})).unwrap();

        s.execute("layout.adjust", &json!({"width": 1224, "adjustFontSize": true})).unwrap();

        let d = &s.doc().unwrap().doc;
        assert_eq!(d.story(sid_a).unwrap().char_format_of(0).over.size, Some(20.0), "first frame on unchanged 1224 pt page keeps unit scale");
        let scaled_b = d.story(sid_b).unwrap().char_format_of(0).over.size.unwrap();
        assert!(
            (scaled_b - 20.0 * 2.0_f64.sqrt()).abs() < 1e-6,
            "first frame in thread order on resized page 2 scales story once by sqrt(2), got {scaled_b}"
        );
    }

    #[test]
    fn adjust_layout_assigns_facing_page_item_by_page_bounds_before_margin_distance() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 612, "height": 792, "margins": 36})).unwrap();
        // Spread 1: left page (page index 1, x in 0..612) has inside=400 (margin box 36..212);
        // right page (page index 2, x in 612..1224) has inside=100 (margin box 712..1188).
        s.execute("layout.marginsAndColumns", &json!({"pages": [1], "margins": {"top": 36, "bottom": 36, "inside": 400, "outside": 36}})).unwrap();
        s.execute("layout.marginsAndColumns", &json!({"pages": [2], "margins": {"top": 36, "bottom": 36, "inside": 100, "outside": 36}})).unwrap();

        // Item centred at x=512 (100 pt left of spine): 300 pt from left margin box, 200 pt from right.
        let id =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 1, "rect": [462, 100, 562, 200]})).unwrap()["id"].as_u64().unwrap());
        s.execute("guide.add", &json!({"spread": 1, "orientation": "vertical", "position": 512, "spreadGuide": true})).unwrap();

        let (left_page_id, assigned_page) = {
            let d = &s.doc().unwrap().doc;
            let before = super::margin_boxes(d);
            let assigned = super::assign_items(d, &before);
            let found = assigned.iter().find(|&&(_, item)| item == id).map(|&(pid, _)| pid);
            (d.spreads[1].pages[0].id, found)
        };
        assert_eq!(assigned_page, Some(left_page_id), "item in left page's inside margin belongs to left page");

        // Widening to 1224 without auto-adjust margins gives left page margin box 36..824 (width 788,
        // old width 176) and right page 1324..2412 (width 1088, old width 476).
        s.execute("layout.adjust", &json!({"width": 1224})).unwrap();

        let d = &s.doc().unwrap().doc;
        let sx_left = 788.0 / 176.0;
        let expected_x0 = 36.0 + sx_left * (462.0 - 36.0);
        let expected_x1 = 36.0 + sx_left * (562.0 - 36.0);
        let b = d.item(id).unwrap().bounds();
        assert!(
            (b.x0 - expected_x0).abs() < 1e-6 && (b.x1 - expected_x1).abs() < 1e-6,
            "item follows left page transform ({expected_x0}..{expected_x1}), got {b:?}"
        );
        let expected_guide = 36.0 + sx_left * (512.0 - 36.0);
        let g = d.spreads[1].pages[0].guides[0].position;
        assert!((g - expected_guide).abs() < 1e-6, "spread vertical guide follows left page ({expected_guide}), got {g}");
    }

    #[test]
    fn adjust_layout_respects_layer_lock_guides_and_moves_hidden_unlocked_guides() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();

        let grid = s.execute("layer.new", &json!({"name": "Grid"})).unwrap()["id"].as_u64().unwrap();
        s.execute("layer.activate", &json!({"id": grid})).unwrap();
        s.execute("guide.add", &json!({"spread": 0, "page": 0, "orientation": "vertical", "position": 306})).unwrap();
        let grid_item = designcraft_doc::ItemId(s.execute("frame.create", &json!({"rect": [36, 36, 306, 396]})).unwrap()["id"].as_u64().unwrap());
        s.execute("layer.set", &json!({"id": grid, "lockGuides": true})).unwrap();

        let hidden = s.execute("layer.new", &json!({"name": "Hidden"})).unwrap()["id"].as_u64().unwrap();
        s.execute("layer.activate", &json!({"id": hidden})).unwrap();
        s.execute("guide.add", &json!({"spread": 0, "page": 0, "orientation": "vertical", "position": 200})).unwrap();
        s.execute("layer.set", &json!({"id": hidden, "visible": false, "showGuides": false})).unwrap();

        // Default adjustLockedContent=false skips the guide on the lockGuides layer, but still moves
        // unlocked objects on that layer and unlocked guides on hidden layers.
        s.execute("layout.adjust", &json!({"width": 1224, "autoAdjustMargins": true})).unwrap();
        let d = &s.doc().unwrap().doc;
        let guides = &d.spreads[0].pages[0].guides;
        assert!((guides[0].position - 306.0).abs() < 1e-6, "lockGuides layer guide stays put: {:?}", guides[0]);
        assert!((guides[1].position - 400.0).abs() < 1e-6, "hidden unlocked guide still moves: {:?}", guides[1]);
        let gb = d.item(grid_item).unwrap().bounds();
        assert!((gb.x0 - 72.0).abs() < 1e-6 && (gb.x1 - 612.0).abs() < 1e-6, "item on lockGuides layer still moves: {gb:?}");

        // Shared adjustLayout path in layout.marginsAndColumns also respects Layer.lock_guides.
        s.execute("layout.marginsAndColumns", &json!({"margins": {"top": 36, "bottom": 36, "inside": 144, "outside": 72}, "adjustLayout": true}))
            .unwrap();
        let d = &s.doc().unwrap().doc;
        let guides = &d.spreads[0].pages[0].guides;
        assert!((guides[0].position - 306.0).abs() < 1e-6, "marginsAndColumns skips lockGuides layer guide: {:?}", guides[0]);
        assert!(guides[1].position > 400.0, "marginsAndColumns moves hidden unlocked guide: {:?}", guides[1]);

        // adjustLockedContent=true overrides Layer.lock_guides.
        s.execute("layout.adjust", &json!({"width": 612, "autoAdjustMargins": true, "adjustLockedContent": true})).unwrap();
        let guides = &s.doc().unwrap().doc.spreads[0].pages[0].guides;
        assert!((guides[0].position - 153.0).abs() < 1e-6, "adjustLockedContent moves lockGuides layer guide: {:?}", guides[0]);
    }

    #[test]
    fn adjust_layout_bleed_only_does_not_reject_existing_oversize_margins() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        s.edit(|d, _| {
            std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].margins.inside = 400.0;
            std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].margins.outside = 400.0;
            Ok(())
        })
        .unwrap();

        s.execute("layout.adjust", &json!({"bleed": 9.0})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.bleed, [9.0; 4]);
    }

    #[test]
    fn document_setup_adjust_layout_turning_facing_pages_off_keeps_page3_aligned() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4, "facingPages": true, "width": 612, "height": 792})).unwrap();
        s.execute("layout.documentSetup", &json!({"margins": {"top": 36, "bottom": 36, "inside": 72, "outside": 36}})).unwrap();

        let item2 =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 1, "rect": [36, 100, 236, 200]})).unwrap()["id"].as_u64().unwrap());
        let item3 =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 1, "rect": [684, 100, 884, 200]})).unwrap()["id"].as_u64().unwrap());
        let item4 =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 2, "rect": [36, 100, 236, 200]})).unwrap()["id"].as_u64().unwrap());
        s.execute("guide.add", &json!({"spread": 1, "page": 1, "orientation": "vertical", "position": 750})).unwrap();

        s.execute("layout.documentSetup", &json!({"facingPages": false, "adjustLayout": true})).unwrap();

        let d = &s.doc().unwrap().doc;
        assert_eq!(d.spreads.len(), 4);
        d.check().unwrap();
        assert_eq!(d.page_of_item(item3), Some(2));
        let b3 = d.item(item3).unwrap().bounds();
        assert!((b3.x0 - 72.0).abs() < 1e-6 && (b3.x1 - 272.0).abs() < 1e-6, "page 3 item stays aligned to its margin: {b3:?}");
        let b2 = d.item(item2).unwrap().bounds();
        assert!((b2.x0 - 72.0).abs() < 1e-6 && (b2.x1 - 272.0).abs() < 1e-6, "page 2 item shifts to Single left margin: {b2:?}");
        let b4 = d.item(item4).unwrap().bounds();
        assert!((b4.x0 - 72.0).abs() < 1e-6 && (b4.x1 - 272.0).abs() < 1e-6, "page 4 item shifts to Single left margin: {b4:?}");
        let g3 = d.spreads[2].pages[0].guides[0].position;
        assert!((g3 - 138.0).abs() < 1e-6, "page 3 guide tracks its new margin box (138.0), got {g3}");

        // Simultaneous repagination + width resize scales page 3's item relative to page 3's margins.
        let mut s2 = Session::new();
        s2.execute("file.new", &json!({"pages": 4, "facingPages": true, "width": 612, "height": 792})).unwrap();
        s2.execute("layout.documentSetup", &json!({"margins": {"top": 36, "bottom": 36, "inside": 72, "outside": 36}})).unwrap();
        let item3_w =
            designcraft_doc::ItemId(s2.execute("frame.create", &json!({"spread": 1, "rect": [684, 100, 884, 200]})).unwrap()["id"].as_u64().unwrap());

        s2.execute("layout.documentSetup", &json!({"facingPages": false, "width": 800, "adjustLayout": true})).unwrap();

        let d2 = &s2.doc().unwrap().doc;
        d2.check().unwrap();
        assert_eq!(d2.page_of_item(item3_w), Some(2));
        let b3_w = d2.item(item3_w).unwrap().bounds();
        let expected_x1 = 72.0 + 200.0 * (692.0 / 504.0);
        assert!((b3_w.x0 - 72.0).abs() < 1e-6 && (b3_w.x1 - expected_x1).abs() < 1e-6, "page 3 item scales to 72..{expected_x1}, got {b3_w:?}");
    }

    #[test]
    fn adjust_layout_margins_only_keeps_page_size_offset_guides_aligned() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 612, "height": 792, "margins": 36})).unwrap();
        s.execute("layout.pageSize", &json!({"pages": [2], "width": 800})).unwrap();
        s.execute("guide.add", &json!({"spread": 1, "page": 0, "orientation": "vertical", "position": -152.0})).unwrap();

        s.execute("layout.adjust", &json!({"margins": 72})).unwrap();

        let d = &s.doc().unwrap().doc;
        let pg = &d.spreads[1].pages[0];
        let g = pg.guides[0].position;
        let mb = pg.margin_rect();
        let pb = pg.bounds();
        assert!((g - mb.x0).abs() < 1e-6, "page 2 guide stays aligned to its margin ({}), got {g}", mb.x0);
        assert!(g >= pb.x0 && g <= pb.x1, "page 2 guide {g} lies inside page bounds {pb:?}");
    }

    #[test]
    fn document_setup_adjust_layout_spine_centered_item_matches_repaginate_page() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4, "facingPages": true, "width": 612, "height": 792})).unwrap();
        s.execute("layout.documentSetup", &json!({"margins": {"top": 36, "bottom": 36, "inside": 72, "outside": 36}})).unwrap();

        let id =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 1, "rect": [-9, 100, 1233, 200]})).unwrap()["id"].as_u64().unwrap());

        s.execute("layout.documentSetup", &json!({"facingPages": false, "adjustLayout": true})).unwrap();

        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        assert_eq!(d.page_of_item(id), Some(2));
        let b = d.item(id).unwrap().bounds();
        assert!((b.x0 - (-621.0)).abs() < 1e-6 && (b.x1 - 621.0).abs() < 1e-6, "spine-centered item uses page 3 transform (-621..621), got {b:?}");
    }

    #[test]
    fn document_setup_without_adjust_layout_keeps_right_page_item_offset_when_facing_and_width_change() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": false, "width": 612, "height": 792})).unwrap();
        let id =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 2, "rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap());

        s.execute("layout.documentSetup", &json!({"facingPages": true, "width": 400})).unwrap();

        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        assert_eq!(d.page_of_item(id), Some(2));
        let (si, pi) = d.page_loc(2).unwrap();
        let page_x = d.spreads[si].pages[pi].x;
        let b = d.item(id).unwrap().bounds();
        assert!(
            (b.x0 - (page_x + 100.0)).abs() < 1e-6 && (b.x1 - (page_x + 200.0)).abs() < 1e-6,
            "frame keeps 100 pt from its page's left edge, got {b:?} on page at {page_x}"
        );
    }

    #[test]
    fn adjust_layout_auto_margins_keeps_unchanged_mixed_size_inherited_page_and_items() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        s.execute("layout.pageSize", &json!({"pages": [1], "width": 1224})).unwrap();
        assert!(!s.doc().unwrap().doc.page(0).unwrap().local_margins);

        let item0 =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 0, "rect": [36, 100, 236, 200]})).unwrap()["id"].as_u64().unwrap());
        let item1 =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 1, "rect": [36, 100, 236, 200]})).unwrap()["id"].as_u64().unwrap());

        s.execute("layout.adjust", &json!({"width": 1224, "autoAdjustMargins": true})).unwrap();

        let d = &s.doc().unwrap().doc;
        let p0 = d.page(0).unwrap();
        let p1 = d.page(1).unwrap();
        assert_eq!((p0.margins.top, p0.margins.bottom, p0.margins.inside, p0.margins.outside), (36.0, 36.0, 36.0, 36.0));
        assert!(p0.local_margins, "unchanged custom-size page keeps its own margins locally");
        let b0 = d.item(item0).unwrap().bounds();
        assert!((b0.x0 - 36.0).abs() < 1e-6 && (b0.x1 - 236.0).abs() < 1e-6, "item on unchanged page stays untouched: {b0:?}");

        assert_eq!((p1.margins.top, p1.margins.bottom, p1.margins.inside, p1.margins.outside), (36.0, 36.0, 72.0, 72.0));
        assert!(!p1.local_margins, "page matching scaled parent still follows parent");
        let b1 = d.item(item1).unwrap().bounds();
        let sx = (1224.0 - 144.0) / (612.0 - 72.0);
        let expected_x1 = 72.0 + 200.0 * sx;
        assert!((b1.x0 - 72.0).abs() < 1e-6 && (b1.x1 - expected_x1).abs() < 1e-6, "item on resized page scales to 72..{expected_x1}: {b1:?}");

        s.execute("layout.marginsAndColumns", &json!({"parent": "A", "margins": 50})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.page(1).unwrap().margins, designcraft_doc::Margins::uniform(50.0));
        assert_eq!(
            (
                d.page(0).unwrap().margins.top,
                d.page(0).unwrap().margins.bottom,
                d.page(0).unwrap().margins.inside,
                d.page(0).unwrap().margins.outside
            ),
            (36.0, 36.0, 36.0, 36.0)
        );
    }

    #[test]
    fn adjust_layout_rejects_unfitting_final_margins_on_mixed_size_inherited_page_without_mutation() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        s.execute("layout.pageSize", &json!({"pages": [2], "height": 200})).unwrap();
        assert!(!s.doc().unwrap().doc.page(1).unwrap().local_margins);

        let item0 =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 0, "rect": [36, 100, 236, 200]})).unwrap()["id"].as_u64().unwrap());
        let item1 =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 1, "rect": [36, 50, 236, 150]})).unwrap()["id"].as_u64().unwrap());

        let snapshot = |s: &Session| {
            let st = s.doc().unwrap();
            let d = &st.doc;
            let p0 = d.page(0).unwrap();
            let p1 = d.page(1).unwrap();
            (
                st.history.undo.len(),
                (d.settings.page_width, d.settings.page_height, d.settings.bleed),
                (p0.width, p0.height, p0.margins),
                (p1.width, p1.height, p1.margins),
                d.parents[0].pages[0].margins,
                (d.item(item0).unwrap().bounds(), d.item(item1).unwrap().bounds()),
            )
        };

        // Subcase (a): explicit margins fit 792 pt page 1 & parent, but exceed 200 pt inherited page 2.
        let before_a = snapshot(&s);
        assert!(
            s.execute("layout.adjust", &json!({"width": 800, "margins": {"top": 120, "bottom": 120, "inside": 36, "outside": 36}, "bleed": 9}))
                .is_err()
        );
        assert_eq!(snapshot(&s), before_a, "rejected explicit margins leave document and undo history untouched");

        // Subcase (b): shrinking document height below inherited page's vertical margins is rejected atomically.
        s.execute("layout.marginsAndColumns", &json!({"parent": "A", "margins": {"top": 80, "bottom": 80, "inside": 36, "outside": 36}})).unwrap();
        let before_b = snapshot(&s);
        assert!(s.execute("layout.adjust", &json!({"height": 150, "bleed": 9})).is_err());
        assert_eq!(snapshot(&s), before_b, "rejected height shrink leaves document and undo history untouched");

        // Subcase (c): shorter inherited page keeps its own scaled margins instead of taking unfitting parent margins.
        let mut s2 = Session::new();
        s2.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        s2.execute("layout.pageSize", &json!({"pages": [2], "height": 200})).unwrap();
        assert!(!s2.doc().unwrap().doc.page(1).unwrap().local_margins);
        s2.edit(|d, _| {
            let pg = &mut std::sync::Arc::make_mut(&mut d.parents[0]).pages[0];
            pg.margins.top = 150.0;
            pg.margins.bottom = 150.0;
            Ok(())
        })
        .unwrap();

        s2.execute("layout.adjust", &json!({"width": 1224, "autoAdjustMargins": true})).unwrap();

        let p1 = s2.doc().unwrap().doc.page(1).unwrap();
        assert_eq!((p1.margins.top, p1.margins.bottom, p1.margins.inside, p1.margins.outside), (36.0, 36.0, 72.0, 72.0));
        assert!((p1.margin_rect().height() - 128.0).abs() < 1e-6, "margin box keeps valid positive height: {:?}", p1.margin_rect());
        assert!(p1.local_margins, "divergent scaled page is marked local instead of overwritten by parent");
    }

    #[test]
    fn adjust_layout_keeps_locked_items_and_guides_on_their_page_when_the_page_moves() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 612, "height": 792, "margins": 36})).unwrap();
        // The right page of spread 1 spans 612..1224.
        let locked =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 1, "rect": [700, 100, 800, 200]})).unwrap()["id"].as_u64().unwrap());
        s.execute("object.lock", &json!({"ids": [locked.0]})).unwrap();
        let free = s.execute("frame.create", &json!({"spread": 1, "rect": [650, 300, 750, 400]})).unwrap()["id"].as_u64().unwrap();
        let child =
            designcraft_doc::ItemId(s.execute("frame.create", &json!({"spread": 1, "rect": [800, 300, 900, 400]})).unwrap()["id"].as_u64().unwrap());
        s.execute("object.group", &json!({"ids": [free, child.0]})).unwrap();
        s.edit(|d, _| {
            d.item_mut(child).unwrap().locked = true;
            Ok(())
        })
        .unwrap();
        s.execute("guide.add", &json!({"spread": 1, "page": 1, "orientation": "vertical", "position": 800})).unwrap();
        s.edit(|d, _| {
            std::sync::Arc::make_mut(&mut d.spreads[1]).pages[1].guides[0].locked = true;
            Ok(())
        })
        .unwrap();

        s.execute("layout.adjust", &json!({"width": 1224, "autoAdjustMargins": true})).unwrap();

        let d = &s.doc().unwrap().doc;
        let page = d.spreads[1].pages[1].bounds();
        let (before, after) = (designcraft_geom::Rect::new(700.0, 100.0, 800.0, 200.0), d.item(locked).unwrap().bounds());
        assert!((after.width() - before.width()).abs() < 1e-6 && (after.height() - before.height()).abs() < 1e-6, "keeps its size: {after:?}");
        assert!(
            (after.x0 - page.x0 - (before.x0 - 612.0)).abs() < 1e-6 && (after.y0 - before.y0).abs() < 1e-6,
            "keeps its place on the moved page {page:?}: {after:?}"
        );
        let cb = d.item(child).unwrap().bounds();
        assert!((cb.x0 - page.x0 - (800.0 - 612.0)).abs() < 1e-6 && (cb.width() - 100.0).abs() < 1e-6, "locked group child too: {cb:?}");
        let g = d.spreads[1].pages[1].guides[0].position;
        assert!((g - page.x0 - (800.0 - 612.0)).abs() < 1e-6, "locked guide too: {g}");
    }

    #[test]
    fn adjust_layout_keeps_guides_on_their_page_when_renumbering_moves_it_across_the_spine() {
        for (locked, resize) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 612, "height": 792, "margins": 36})).unwrap();
            // Pages 2 and 3 face each other: page 3 is the right page, from 612.
            s.execute("guide.add", &json!({"spread": 1, "page": 1, "orientation": "vertical", "position": 800})).unwrap();
            s.edit(|d, _| {
                std::sync::Arc::make_mut(&mut d.spreads[1]).pages[1].guides[0].locked = locked;
                Ok(())
            })
            .unwrap();
            // Starting at 2 makes page 3 a left page that opens its own spread.
            let mut setup = json!({"startPage": 2, "adjustLayout": true});
            if resize {
                setup["width"] = json!(1224);
            }
            s.execute("layout.documentSetup", &setup).unwrap();
            let d = &s.doc().unwrap().doc;
            let page = d.page(2).unwrap();
            assert_eq!(page.x, 0.0, "page 3 moved to the start of its spread");
            let offset = page.guides[0].position - page.x;
            // A locked guide keeps its 188 pt from the page edge; another follows the margin box when the page grows.
            let want = if locked || !resize { 188.0 } else { 36.0 + (1224.0 - 72.0) / (612.0 - 72.0) * (188.0 - 36.0) };
            assert!((offset - want).abs() < 1e-6, "locked {locked}, resized {resize}: guide {offset} pt into the page, wanted {want}");
        }
    }

    #[test]
    fn adjust_layout_keeps_an_unlocked_spread_guide_without_margin_change_where_it_was() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 612, "height": 792, "margins": 36})).unwrap();
        s.execute("layout.documentSetup", &json!({"binding": "rightToLeft"})).unwrap();
        // No page: the guide is stored on the spread's first page, the right one, from 612.
        s.execute("guide.add", &json!({"spread": 1, "orientation": "vertical", "position": 100, "spreadGuide": true})).unwrap();
        let stored = s.doc().unwrap().doc.spreads[1].pages.iter().position(|p| !p.guides.is_empty()).unwrap();
        assert_eq!(s.doc().unwrap().doc.spreads[1].pages[stored].x, 612.0);
        s.execute("layout.documentSetup", &json!({"facingPages": false, "adjustLayout": true})).unwrap();
        let d = &s.doc().unwrap().doc;
        let g: Vec<f64> = d.spreads.iter().flat_map(|sp| sp.pages.iter().flat_map(|p| p.guides.iter().map(|g| g.position))).collect();
        assert_eq!(g, [100.0], "the guide stays 100 pt from the spread's left edge");
    }

    #[test]
    fn adjust_layout_keeps_a_spread_guide_over_the_page_it_lay_over() {
        for (command, params) in [("layout.adjust", json!({"width": 475})), ("layout.documentSetup", json!({"width": 475, "adjustLayout": true}))] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 5, "facingPages": true, "width": 660, "height": 792, "margins": 36})).unwrap();
            let right = s.doc().unwrap().doc.spreads[1].pages[1].id;
            // Stored on the left page, over the right one.
            s.execute("guide.add", &json!({"spread": 1, "page": 0, "orientation": "vertical", "position": 842, "spreadGuide": true})).unwrap();
            s.execute(command, &params).unwrap();
            let sp = &s.doc().unwrap().doc.spreads[1];
            let page = sp.pages.iter().find(|p| p.id == right).unwrap();
            let guide = sp.pages.iter().flat_map(|p| &p.guides).find(|g| g.spread).unwrap();
            assert!(
                guide.position >= page.x && guide.position < page.x + page.width,
                "{command}: the guide at {} is not over the page at {}",
                guide.position,
                page.x
            );
        }
    }

    #[test]
    fn adjust_layout_scales_endnotes_with_the_endnote_frame() {
        let size_of = |s: &Session, needle: &str| {
            let d = &s.doc().unwrap().doc;
            let st = d.story(d.endnote_story.unwrap()).unwrap();
            let at = st.text.find(needle).unwrap();
            let (_, base) = d.styles.resolve_para(&st.paras[st.para_at(at)]);
            d.styles.resolve_char(&base, st.char_format_of(at)).size
        };
        let setup = || {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
            let a = s.execute("frame.create", &json!({"rect": [36, 36, 576, 300], "content": "text", "text": "Alpha beta."})).unwrap();
            s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
            let frame = s.execute("endnote.insert", &json!({"text": "First source."})).unwrap()["frame"].as_u64().unwrap();
            (s, frame)
        };

        let (mut s, _) = setup();
        let before = size_of(&s, "First source.");
        s.execute("layout.adjust", &json!({"width": 1224, "height": 1584, "autoAdjustMargins": true, "adjustFontSize": true})).unwrap();
        // The endnote frame's story is made again after the edit: the scaled size has to survive that.
        assert!((size_of(&s, "First source.") - 2.0 * before).abs() < 1e-6, "endnote text scales with its frame");

        let (mut s, frame) = setup();
        s.execute("object.lock", &json!({"ids": [frame]})).unwrap();
        s.execute("layout.adjust", &json!({"width": 1224, "height": 1584, "autoAdjustMargins": true, "adjustFontSize": true})).unwrap();
        assert!((size_of(&s, "First source.") - before).abs() < 1e-6, "a locked endnote frame keeps its text size");
    }

    #[test]
    fn adjust_layout_scales_grep_styled_text_from_its_styled_size() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        s.execute("style.character.create", &json!({"name": "Big", "chars": {"size": 20.0}})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 576, 300], "content": "text", "text": "Year 2026 ends"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("type.para", &json!({"attrs": {"grepStyles": [{"style": "Big", "pattern": "\\d+"}]}})).unwrap();

        s.execute("layout.adjust", &json!({"width": 1224, "height": 1584, "adjustFontSize": true})).unwrap();

        let st = s.doc().unwrap().doc.story(sid).unwrap().clone();
        st.check().unwrap();
        assert_eq!(st.char_format_of(st.text.find("2026").unwrap()).over.size, Some(40.0), "the GREP style's 20 pt, doubled");
        let (plain, digits) = (st.char_format_of(0).over.size.unwrap(), st.char_format_of(st.text.find("2026").unwrap()).over.size.unwrap());
        assert!(digits > plain, "the styled digits stay larger than the text around them");
    }

    #[test]
    fn adjust_layout_scales_list_labels_and_the_trailing_empty_paragraph() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Small", "chars": {"size": 8.0}})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 576, 300], "content": "text", "text": "One\nTwo\n"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 7})).unwrap();
        s.execute("type.para", &json!({"attrs": {"listType": "bullets"}})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 8, "focus": 8})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Small"})).unwrap();
        let resolved = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            let st = d.story(sid).unwrap();
            let base = |pi: usize| d.styles.resolve_para(&st.paras[pi]).1;
            // The bullet is set in its paragraph's character defaults; new typing in the last,
            // empty paragraph takes the format before it.
            (base(0).size, d.styles.resolve_char(&base(2), st.char_format_at(st.text.len())).size)
        };
        let (label, typing) = resolved(&s);

        s.execute("layout.adjust", &json!({"width": 1224, "height": 1584, "adjustFontSize": true})).unwrap();

        let (label2, typing2) = resolved(&s);
        assert!((label2 - 2.0 * label).abs() < 1e-6, "the bullet doubles: {label} -> {label2}");
        assert!((typing2 - 2.0 * typing).abs() < 1e-6, "the empty last paragraph doubles its own size: {typing} -> {typing2}");
        s.doc().unwrap().doc.story(sid).unwrap().check().unwrap();
    }

    #[test]
    fn adjust_layout_scales_anchored_objects_and_tables_with_their_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 36})).unwrap();
        let host = s.execute("frame.create", &json!({"rect": [36, 36, 576, 500], "content": "text", "text": "Host text"})).unwrap();
        let sid = designcraft_doc::StoryId(host["story"].as_u64().unwrap());
        let boxed = designcraft_doc::ItemId(s.execute("frame.create", &json!({"rect": [0, 0, 50, 20]})).unwrap()["id"].as_u64().unwrap());
        s.edit(|d, _| {
            let item = d.item(boxed).unwrap().clone();
            d.spread_mut(designcraft_doc::SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != boxed);
            d.story_mut(sid).unwrap().insert_object(4, designcraft_doc::AnchoredObject::new(item, designcraft_doc::AnchorPosition::default()));
            Ok(())
        })
        .unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        let table = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
        let grid = |s: &Session| {
            let st = s.doc().unwrap().doc.story(sid).unwrap().clone();
            let t = &st.tables[&table];
            (st.objects[0].size(), t.columns.iter().map(|c| c.width).collect::<Vec<_>>(), t.rows.iter().map(|r| r.height).collect::<Vec<_>>())
        };
        let (size, widths, heights) = grid(&s);

        s.execute("layout.adjust", &json!({"width": 1224, "height": 1584, "adjustFontSize": true})).unwrap();

        let (size2, widths2, heights2) = grid(&s);
        assert!((size2.0 - 2.0 * size.0).abs() < 1e-6 && (size2.1 - 2.0 * size.1).abs() < 1e-6, "the anchored frame doubles: {size:?} -> {size2:?}");
        assert!(widths.iter().zip(&widths2).all(|(a, b)| (b - 2.0 * a).abs() < 1e-6), "{widths:?} -> {widths2:?}");
        assert!(heights.iter().zip(&heights2).all(|(a, b)| (b - 2.0 * a).abs() < 1e-6), "{heights:?} -> {heights2:?}");
        s.doc().unwrap().doc.check().unwrap();
    }
}
