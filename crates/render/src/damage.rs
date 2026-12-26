//! Damage: which parts of the spreads changed between two versions of a document, so a view can
//! repaint just those regions (typing in a frame repaints the frame, not the window).
//!
//! Conservative: anything whose effect can reach beyond the changed items' own bounds (styles,
//! swatches, layers, parent pages, placed files, text wrap, effects, text that other stories show through
//! cross-references, variables or footnote numbers) reports "everything" (`None`).

use std::collections::HashMap;
use std::sync::Arc;

use designcraft_doc::{Document, Item, ItemId, SpreadRef, Story, StoryId};
use designcraft_geom::Rect;

use crate::fx::max_scale;

/// Changed regions in spread coordinates, or `None` when the whole view must be repainted.
pub fn damage(old: &Document, new: &Document) -> Option<Vec<(SpreadRef, Rect)>> {
    damage_with(old, new, None)
}

/// [`damage`] using the composition cache: of a changed story, only the frames whose composed
/// text actually changed are damaged (typing on page 40 of a chapter repaints page 40).
pub fn damage_with(old: &Document, new: &Document, cache: Option<&designcraft_compose::Cache>) -> Option<Vec<(SpreadRef, Rect)>> {
    if std::ptr::eq(old, new) {
        return Some(vec![]);
    }
    if !Arc::ptr_eq(&old.styles, &new.styles)
        || old.swatches != new.swatches
        || old.layers != new.layers
        || old.settings != new.settings
        // Assigning a profile (without converting) changes how every colour displays.
        || old.color_profiles != new.color_profiles
        || old.sections != new.sections
        || old.title != new.title
        || old.text_variables != new.text_variables
        // Their exceptions hyphenate text.
        || old.dictionaries != new.dictionaries
        || old.footnote_options != new.footnote_options
        || old.xref_formats != new.xref_formats
        || old.spreads.len() != new.spreads.len()
        || old.parents.len() != new.parents.len()
        || old.parents.iter().zip(&new.parents).any(|(a, b)| !Arc::ptr_eq(a, b))
        // A relinked or updated file changes what unchanged items show.
        || old.assets.len() != new.assets.len()
        || old.assets.iter().zip(&new.assets).any(|((ka, a), (kb, b))| ka != kb || !Arc::ptr_eq(a, b))
    {
        return None;
    }
    let mut out: Vec<(SpreadRef, Rect)> = Vec::new();
    // Stories whose text or frames changed (a resized frame reflows the rest of its thread).
    let mut stories: std::collections::BTreeSet<StoryId> = std::collections::BTreeSet::new();
    // Items.
    for (si, (a, b)) in old.spreads.iter().zip(&new.spreads).enumerate() {
        if Arc::ptr_eq(a, b) {
            continue;
        }
        if a.pages != b.pages {
            return None;
        }
        let olds: HashMap<ItemId, &Arc<Item>> = a.items.iter().map(|i| (i.id, i)).collect();
        let news: HashMap<ItemId, &Arc<Item>> = b.items.iter().map(|i| (i.id, i)).collect();
        // Stacking order changes affect overlaps: repaint the moved items' areas too.
        for (id, it) in &news {
            match olds.get(id) {
                Some(o) if Arc::ptr_eq(o, it) => {}
                Some(o) => {
                    out.push((SpreadRef::Doc(si), item_area(o)?));
                    out.push((SpreadRef::Doc(si), item_area(it)?));
                    stories.extend(text_stories(o).into_iter().chain(text_stories(it)));
                }
                None => {
                    out.push((SpreadRef::Doc(si), item_area(it)?));
                    stories.extend(text_stories(it));
                }
            }
        }
        for (id, o) in &olds {
            if !news.contains_key(id) {
                out.push((SpreadRef::Doc(si), item_area(o)?));
                stories.extend(text_stories(o));
            }
        }
        let order =
            |v: &designcraft_doc::ItemList| v.iter().map(|i| i.id).filter(|id| olds.contains_key(id) && news.contains_key(id)).collect::<Vec<_>>();
        if order(&a.items) != order(&b.items) {
            // Reordered: repaint every item whose rank changed (cheap to over-approximate).
            for it in b.items.iter() {
                out.push((SpreadRef::Doc(si), item_area(it)?));
            }
        }
    }
    // Stories.
    let ids: std::collections::BTreeSet<StoryId> = old.stories.keys().chain(new.stories.keys()).copied().collect();
    let mut changed_text = false;
    for sid in ids {
        let (a, b) = (old.stories.get(&sid), new.stories.get(&sid));
        let edited = !matches!((a, b), (Some(a), Some(b)) if Arc::ptr_eq(a, b));
        if !edited && !stories.contains(&sid) {
            continue;
        }
        changed_text |= edited;
        // Footnote numbers continue across stories.
        if a.map_or(0, |s| s.notes.len()) != b.map_or(0, |s| s.notes.len()) {
            return None;
        }
        // Its anchored objects' text wrap reflows the other stories on its spreads.
        for d in [old, new] {
            for other in designcraft_compose::wrap::wrapped_by(d, sid) {
                for f in d.story(other).map(|s| s.frames.clone()).unwrap_or_default() {
                    out.push(frame_area(d, f)?);
                }
            }
        }
        // Only the frames whose composition changed, when the previous composition is known.
        if let (Some(c), Some(_), Some(_)) = (cache, a, b)
            && let Some(prev) = c.composed_for(old, sid)
        {
            let cur = c.get(new, sid, None);
            let changed = designcraft_compose::Cache::changed_frames(&prev, &cur);
            for f in changed {
                out.extend(changed_frame_areas(old, new, f)?);
            }
            continue;
        }
        for (d, st) in [(old, a), (new, b)] {
            let Some(st) = st else { continue };
            for f in &st.frames {
                let (r, area) = frame_area(d, *f)?;
                out.push((r, area));
            }
        }
    }
    if reaches_other_stories(old, new, &stories, changed_text) {
        return None;
    }
    // Parent-page frames aren't in `out` (parents are compared above); anything on a parent
    // spread already returned None.
    if out.iter().any(|(r, _)| !matches!(r, SpreadRef::Doc(_))) {
        return None;
    }
    Some(out)
}

/// Can the changed stories (`moved`: text or frames changed) change what other, unchanged stories
/// show? Other stories can show their text (cross-references, running headers) or their pages,
/// which a reflow without an edit (a resized frame) moves too. Footnote numbers run through the
/// document in the order the stories start: moving a footnoted story's first frame renumbers
/// the other footnoted stories.
fn reaches_other_stories(old: &Document, new: &Document, moved: &std::collections::BTreeSet<StoryId>, changed_text: bool) -> bool {
    if (changed_text || !moved.is_empty()) && new.stories.values().any(|s| shows_other_text(new, s)) {
        return true;
    }
    if !moved.iter().any(|sid| [old, new].iter().any(|d| d.story(*sid).is_some_and(|s| !s.notes.is_empty()))) {
        return false;
    }
    // One numbering walk for each document, not one per footnoted story.
    let (before, after) = (old.number_starts(), new.number_starts());
    new.stories.values().filter(|s| !s.notes.is_empty()).any(|s| before.footnote(s.id) != after.footnote(s.id))
}

/// Stories of the text frames in an item (groups included).
fn text_stories(it: &Item) -> Vec<StoryId> {
    let mut v = Vec::new();
    it.walk(&mut |i| {
        if let Some(t) = i.text_frame() {
            v.push(t.story);
        }
    });
    v
}

/// Does the story show text generated from other stories or pages?
fn shows_other_text(d: &Document, s: &Story) -> bool {
    // Table cells, footnotes and endnotes show variables and cross-references too.
    d.toc_of_story(s.id).is_some()
        || designcraft_compose::vars::story_any(s, 0, &|t| {
            !t.xrefs.is_empty() || t.text.chars().any(|c| designcraft_doc::vars::var_index(c).is_some_and(|i| !static_variable(d, i)))
        })
}

/// A variable whose value comes only from its definition (compared above), never from other
/// stories or pages: custom text and imported results.
fn static_variable(d: &Document, i: usize) -> bool {
    use designcraft_doc::vars::VarKind;
    d.text_variables.get(i).is_some_and(|v| matches!(v.kind, VarKind::Custom { .. } | VarKind::Imported { .. }))
}

/// Area an item paints (spread coordinates), or None when it can't be bounded cheaply.
fn item_area(it: &Item) -> Option<Rect> {
    let mut ok = true;
    it.walk(&mut |i| {
        // Text wrap reflows other frames. A nested item's effects are drawn through its parents'
        // transforms, which can scale how far they reach.
        if i.has_wrap() || !std::ptr::eq(i, it) && i.any_effects() {
            ok = false;
        }
    });
    if !ok {
        return None;
    }
    // The stroke and the effects' spread are drawn through the item's transform. The item's own
    // drop shadow and outer glow reach `fx::outset_scaled` past what it paints; its inner effects
    // and feathers stay inside the shape.
    let scale = max_scale(it.xf)?;
    let stroke = it.stroke.extent().max(0.0) * scale;
    let pad = stroke + 2.0 + crate::fx::outset_scaled(it, scale);
    if !pad.is_finite() {
        return None;
    }
    Some(painted_bounds(it)?.inflate(pad, pad))
}

/// How far a text frame's glyphs paint past its text box: descenders below a frame fitted to its
/// last baseline, italics, swashes and big initials.
const GLYPH_OVERHANG: f64 = 24.0;

/// An item's bounds, grown to its text: text is composed in the box around the frame's path in
/// the frame's own coordinates, which a sheared then rotated frame turns past its path's bounds.
/// Its children's bounds include their strokes and, for text frames, their glyphs' overhang. None
/// when a child's transform is not finite.
fn painted_bounds(it: &Item) -> Option<Rect> {
    let mut b = it.bounds();
    if it.is_text_frame() {
        // The allowance applies in the frame's own axes: a turned frame's ink reaches past its
        // turned box's bounding box, which a pad applied after the transform would miss.
        b = b.union(it.xf.transform_rect_bbox(it.inner_bounds().inflate(GLYPH_OVERHANG, GLYPH_OVERHANG)));
    }
    for c in it.children() {
        let pad = c.stroke.extent().max(0.0) * max_scale(c.xf)?;
        b = b.union(it.xf.transform_rect_bbox(painted_bounds(c)?.inflate(pad, pad)));
    }
    Some(b)
}

/// The areas of changed frame `f` before and after an edit. None (repaint everything) for a
/// text frame anchored in either document: it isn't on a spread there (so it has no area of its
/// own here) but is drawn inside the text it is anchored in, wherever that is laid out, also when
/// it is on a spread in the other document. A frame that is neither on a spread nor anchored in
/// either document is drawn nowhere and adds nothing. Anchored items are searched (a scan of the
/// whole document) only in a version where the frame is not on a spread: item ids are unique in
/// a document, and anchoring takes an item off its spread.
fn changed_frame_areas(old: &Document, new: &Document, f: ItemId) -> Option<Vec<(SpreadRef, Rect)>> {
    let mut areas = Vec::new();
    for d in [old, new] {
        if d.find(f).is_some() {
            areas.push(frame_area(d, f)?);
        } else if d.anchored_item(f).is_some() {
            return None;
        }
    }
    Some(areas)
}

/// A text frame's area: its spread and bounds with room for glyph overhang.
fn frame_area(d: &Document, f: ItemId) -> Option<(SpreadRef, Rect)> {
    let loc = d.find(f)?;
    let it = d.item_at(&loc)?;
    let pxf = d.parent_xf(&loc);
    let b = pxf.transform_rect_bbox(painted_bounds(it)?);
    // Overhang of italics, swashes and big initials, and anchored objects pinned to lines.
    let glyph = GLYPH_OVERHANG * max_scale(pxf * it.xf)?.max(1.0);
    Some((loc.spread, b.inflate(glyph + 0.1 * b.width().max(b.height()), glyph)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_doc::ParaFormat;
    use designcraft_doc::build::NewDocument;

    #[test]
    fn typing_damages_only_the_frame() {
        let mut d = Document::new(&NewDocument { pages: 2, ..Default::default() });
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 72.0, 300.0, 200.0), lid, "Hello", ParaFormat::default()).unwrap();
        let (_, _) = d.add_text_frame(SpreadRef::Doc(1), Rect::new(72.0, 72.0, 300.0, 200.0), lid, "Other", ParaFormat::default()).unwrap();
        let old = d.clone();
        d.story_mut(sid).unwrap().insert(5, " world");
        let dmg = damage(&old, &d).unwrap();
        assert!(!dmg.is_empty());
        assert!(dmg.iter().all(|(r, rect)| *r == SpreadRef::Doc(0) && rect.contains(designcraft_geom::Point::new(100.0, 100.0))));
        // Nothing changed.
        assert_eq!(damage(&d, &d.clone()).unwrap().len(), 0);
        // A style change repaints everything.
        let old = d.clone();
        d.styles_mut().paragraph.push(designcraft_doc::ParagraphStyle {
            name: "X".into(),
            based_on: None,
            next_style: None,
            para: Default::default(),
            chars: Default::default(),
            shortcut: String::new(),
        });
        assert!(damage(&old, &d).is_none());
        // Moving an item damages where it was and where it is.
        let old = d.clone();
        let id = d.spreads[0].items[0].id;
        d.item_mut(id).unwrap().xf = designcraft_geom::Affine::translate((100.0, 0.0));
        let dmg = damage(&old, &d).unwrap();
        assert!(dmg.iter().any(|(_, r)| r.contains(designcraft_geom::Point::new(100.0, 100.0))));
        assert!(dmg.iter().any(|(_, r)| r.contains(designcraft_geom::Point::new(350.0, 100.0))));
    }

    #[test]
    fn relinking_an_asset_damages_the_frame_showing_it() {
        use designcraft_doc::{Asset, AssetId, Content, Graphic};
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = d.default_layer();
        let aid = AssetId(d.alloc());
        d.assets.insert(aid, Arc::new(Asset { id: aid, name: "a.png".into(), mime: "image/png".into(), ..Default::default() }));
        let mut it = Item::new(
            ItemId(d.alloc()),
            lid,
            designcraft_doc::Shape::Rectangle,
            designcraft_geom::shapes::rectangle(Rect::new(100.0, 100.0, 200.0, 200.0)),
        );
        it.content = Content::Graphic(Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: aid,
            size: (100.0, 100.0),
            xf: designcraft_geom::Affine::IDENTITY,
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        Arc::make_mut(&mut d.spreads[0]).items.push(Arc::new(it));
        let old = d.clone();
        // Relink: the same asset id now holds other bytes; the item itself is unchanged.
        let fresh = Asset { data: designcraft_doc::AssetData::embedded(vec![1, 2, 3]), link: Some("/new/a.png".into()), ..(*d.assets[&aid]).clone() };
        d.assets.insert(aid, Arc::new(fresh));
        let dmg = damage(&old, &d);
        assert!(
            dmg.as_ref().is_none_or(|v| v.iter().any(|(_, r)| r.contains(designcraft_geom::Point::new(150.0, 150.0)))),
            "relink reported damage {dmg:?}"
        );
    }

    #[test]
    fn editing_a_wrapping_anchored_object_damages_the_text_it_wraps() {
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = d.default_layer();
        let (_, a) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 200.0, 200.0), lid, "Anchor", ParaFormat::default()).unwrap();
        let (_, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(300.0, 400.0, 500.0, 600.0), lid, "Wrapped", ParaFormat::default()).unwrap();
        let mut it = designcraft_doc::Item::new(
            designcraft_doc::ItemId(d.alloc()),
            lid,
            designcraft_doc::Shape::Rectangle,
            designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 20.0, 20.0)),
        );
        it.wrap.mode = designcraft_doc::WrapMode::BoundingBox;
        let old = d.clone();
        d.story_mut(a).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new(it, Default::default()));
        let dmg = damage(&old, &d).unwrap();
        assert!(dmg.iter().any(|(_, r)| r.contains(designcraft_geom::Point::new(400.0, 500.0))));
    }

    /// Channels where `old`'s render patched over `new`'s damage differs from `new`'s full render.
    fn patched_diff(old: &Document, new: &Document, (w, h): (u32, u32), zoom: f64) -> usize {
        use crate::{Placed, RenderOptions, Renderer};
        use designcraft_geom::{Affine, Vec2};
        let cache = designcraft_compose::Cache::new();
        let placed = [Placed { spread: SpreadRef::Doc(0), xf: Affine::translate(Vec2::ZERO) }];
        let view = Affine::scale(zoom);
        let mut r = Renderer::new();
        r.threads = 0;
        let opts = RenderOptions::default();
        let mut img = r.render(old, &cache, &placed, (w, h), view, &opts);
        let full = r.render(new, &cache, &placed, (w, h), view, &opts);
        // Patch the damaged pixels.
        let regions = damage(old, new).unwrap();
        let u = regions.iter().map(|(_, r)| *r).reduce(|a, b| a.union(b)).unwrap();
        let x0 = ((u.x0 * zoom).floor().max(0.0)) as u32;
        let y0 = ((u.y0 * zoom).floor().max(0.0)) as u32;
        let x1 = ((u.x1 * zoom).ceil() as u32).min(w);
        let y1 = ((u.y1 * zoom).ceil() as u32).min(h);
        let patch = r.render(new, &cache, &placed, (x1 - x0, y1 - y0), Affine::translate((-(x0 as f64), -(y0 as f64))) * view, &opts);
        for y in y0..y1 {
            for x in x0..x1 {
                let pi = (((y - y0) * (x1 - x0) + (x - x0)) * 4) as usize;
                let ii = ((y * w + x) * 4) as usize;
                img.pixels[ii..ii + 4].copy_from_slice(&patch.pixels[pi..pi + 4]);
            }
        }
        img.pixels.iter().zip(&full.pixels).filter(|(a, b)| a.abs_diff(**b) > 2).count()
    }

    #[test]
    fn patched_render_equals_full_render() {
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 72.0, 300.0, 200.0), lid, "Hello there", ParaFormat::default()).unwrap();
        let old = d.clone();
        d.story_mut(sid).unwrap().insert(5, ", typed");
        let diff = patched_diff(&old, &d, (400, 300), 1.3);
        assert_eq!(diff, 0, "patched image differs from the full render in {diff} channels");
    }

    #[test]
    fn moving_a_sheared_turned_text_frame_leaves_no_trail() {
        use designcraft_geom::Affine;
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = d.default_layer();
        let text = "Lorem ipsum dolor sit amet. ".repeat(60);
        let (f, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 200.0), lid, &text, ParaFormat::default()).unwrap();
        // Sheared outline (its box's corners are outside it, the text's first and last lines in
        // them), then turned: the text reaches past the outline's bounds.
        let it = d.item_mut(f).unwrap();
        it.path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 300.0, 200.0)).transformed(Affine::skew(0.5, 0.0));
        it.xf = Affine::translate((150.0, 60.0)) * Affine::rotate(30f64.to_radians());
        let old = d.clone();
        d.item_mut(f).unwrap().xf = Affine::translate((210.0, 90.0)) * Affine::rotate(30f64.to_radians());
        let diff = patched_diff(&old, &d, (700, 560), 1.0);
        assert_eq!(diff, 0, "the moved text left {diff} stale channels behind");
    }

    #[test]
    fn editing_the_story_of_an_anchored_text_frame_repaints_everything() {
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = d.default_layer();
        let (_, host) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 72.0, 300.0, 200.0), lid, "", ParaFormat::default()).unwrap();
        let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 100.0, 40.0), lid, "Inner", ParaFormat::default()).unwrap();
        let it = d.item(fid).unwrap().clone();
        d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != fid);
        d.story_mut(host).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new(it, Default::default()));
        d.check().unwrap();
        let cache = designcraft_compose::Cache::new();
        let _ = cache.get(&d, sid, None);
        let old = d.clone();
        d.story_mut(sid).unwrap().insert(5, " text");
        assert!(damage(&old, &d).is_none());
        assert!(damage_with(&old, &d, Some(&cache)).is_none());
    }

    /// Only an anchored frame repaints everything: a frame on a spread damages its areas, and
    /// one that is nowhere damages nothing.
    #[test]
    fn changed_frame_areas_repaint_everything_for_anchored_frames_only() {
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = d.default_layer();
        let (on_spread, host) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 72.0, 300.0, 200.0), lid, "", ParaFormat::default()).unwrap();
        let (fid, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 100.0, 40.0), lid, "Inner", ParaFormat::default()).unwrap();
        let it = d.item(fid).unwrap().clone();
        d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != fid);
        d.story_mut(host).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new(it, Default::default()));
        assert!(changed_frame_areas(&d, &d, fid).is_none(), "anchored");
        assert_eq!(changed_frame_areas(&d, &d, on_spread).map(|a| a.len()), Some(2), "before and after");
        assert_eq!(changed_frame_areas(&d, &d, ItemId(u64::MAX)), Some(Vec::new()), "nowhere");
    }

    /// A frame on a spread in one document and anchored in the other repaints everything, both
    /// ways: its anchored placement is drawn inside its host's text, outside the spread area.
    #[test]
    fn a_frame_moving_between_a_spread_and_an_anchor_repaints_everything() {
        let mut on_spread = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = on_spread.default_layer();
        let (_, host) = on_spread.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 72.0, 300.0, 200.0), lid, "", ParaFormat::default()).unwrap();
        let (fid, _) = on_spread.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 100.0, 40.0), lid, "Inner", ParaFormat::default()).unwrap();
        let mut anchored = on_spread.clone();
        let it = anchored.item(fid).unwrap().clone();
        anchored.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != fid);
        anchored.story_mut(host).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new(it, Default::default()));
        assert!(changed_frame_areas(&on_spread, &anchored, fid).is_none(), "spread to anchor");
        assert!(changed_frame_areas(&anchored, &on_spread, fid).is_none(), "anchor to spread");
    }

    #[test]
    fn only_changed_frames_of_a_thread_are_damaged() {
        let mut d = Document::new(&NewDocument { pages: 3, facing_pages: false, ..Default::default() });
        let lid = d.default_layer();
        let text = "Lorem ipsum dolor sit amet. ".repeat(40);
        let (f1, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 72.0, 300.0, 300.0), lid, &text, ParaFormat::default()).unwrap();
        let (f2, _) = d.add_text_frame(SpreadRef::Doc(1), Rect::new(72.0, 72.0, 300.0, 300.0), lid, "", ParaFormat::default()).unwrap();
        let (f3, _) = d.add_text_frame(SpreadRef::Doc(2), Rect::new(72.0, 72.0, 300.0, 300.0), lid, "", ParaFormat::default()).unwrap();
        d.thread(f1, f2).unwrap();
        d.thread(f2, f3).unwrap();
        let cache = designcraft_compose::Cache::new();
        let _ = cache.get(&d, sid, None);
        // Change a word in the last frame's text (same length): only that frame changes.
        let old = d.clone();
        let st = d.story_mut(sid).unwrap();
        let at = st.text.len() - 10;
        st.replace(at..at + 5, "XXXXX");
        let dmg = damage_with(&old, &d, Some(&cache)).unwrap();
        let spreads: Vec<SpreadRef> = dmg.iter().map(|(r, _)| *r).collect();
        assert!(!spreads.contains(&SpreadRef::Doc(0)), "first frame untouched: {dmg:?}");
        assert!(!dmg.is_empty());
        // Without the cache every frame of the thread is damaged.
        let mut all: Vec<SpreadRef> = Vec::new();
        for (r, _) in damage(&old, &d).unwrap() {
            if !all.contains(&r) {
                all.push(r);
            }
        }
        assert_eq!(all.len(), 3);
        // Resizing the first frame reflows the thread: later frames are damaged too.
        let old = d.clone();
        let _ = cache.get(&d, sid, None);
        let it = d.item_mut(f1).unwrap();
        it.path = designcraft_geom::shapes::rectangle(Rect::new(72.0, 72.0, 300.0, 150.0));
        let dmg = damage_with(&old, &d, Some(&cache)).unwrap();
        let spreads: Vec<SpreadRef> = dmg.iter().map(|(r, _)| *r).collect();
        assert!(spreads.contains(&SpreadRef::Doc(1)), "{dmg:?}");
        // A story on another page showing a variable (page numbers, running headers) follows that
        // reflow: the resize damages everything.
        let var = designcraft_doc::vars::var_char(0).unwrap();
        d.add_text_frame(SpreadRef::Doc(2), Rect::new(72.0, 400.0, 300.0, 450.0), lid, &format!("See {var}"), ParaFormat::default()).unwrap();
        let old = d.clone();
        let _ = cache.get(&d, sid, None);
        d.item_mut(f1).unwrap().path = designcraft_geom::shapes::rectangle(Rect::new(72.0, 72.0, 300.0, 120.0));
        assert!(damage_with(&old, &d, Some(&cache)).is_none());
    }

    /// A custom variable shows the same text wherever it sits: moving a text frame elsewhere still
    /// damages only that frame.
    #[test]
    fn a_custom_variable_does_not_make_a_move_damage_everything() {
        use designcraft_doc::vars::{TextVariable, VarKind, var_char};
        let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..Default::default() });
        let lid = d.default_layer();
        d.text_variables.push(TextVariable::new("Client", VarKind::Custom { text: "Acme".into() }));
        let var = var_char(d.text_variables.len() - 1).unwrap();
        let (f, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 72.0, 300.0, 200.0), lid, "Moved", ParaFormat::default()).unwrap();
        d.add_text_frame(SpreadRef::Doc(1), Rect::new(72.0, 72.0, 300.0, 200.0), lid, &format!("For {var}"), ParaFormat::default()).unwrap();
        let old = d.clone();
        d.item_mut(f).unwrap().xf = designcraft_geom::Affine::translate((50.0, 0.0));
        let dmg = damage(&old, &d).expect("bounded damage");
        assert!(dmg.iter().all(|(r, _)| *r == SpreadRef::Doc(0)), "{dmg:?}");
    }

    /// A running header in a table cell or a footnote follows text in other stories: editing
    /// one of those repaints everything.
    #[test]
    fn a_running_header_in_a_cell_or_footnote_follows_other_stories() {
        use designcraft_doc::vars::{TextVariable, Use, VarKind, var_char};
        for in_cell in [true, false] {
            let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..Default::default() });
            let lid = d.default_layer();
            let kind = VarKind::RunningHeader { style: designcraft_doc::BASIC_PARAGRAPH.into(), use_: Use::FirstOnPage, character: false };
            d.text_variables.push(TextVariable::new("Header", kind));
            let var = var_char(d.text_variables.len() - 1).unwrap().to_string();
            let frame = Rect::new(72.0, 72.0, 300.0, 200.0);
            let (_, host) = d.add_text_frame(SpreadRef::Doc(0), frame, lid, "Host", ParaFormat::default()).unwrap();
            let (_, other) = d.add_text_frame(SpreadRef::Doc(1), frame, lid, "Title", ParaFormat::default()).unwrap();
            if in_cell {
                let mut table = designcraft_doc::Table::new(d.alloc(), 1, 1, 0, 0, 100.0);
                table.cells[0].text.insert(0, &var);
                d.story_mut(host).unwrap().insert_table(0, table);
            } else {
                d.story_mut(host).unwrap().insert_note(0, &var, ParaFormat::default()).unwrap();
            }
            let old = d.clone();
            d.story_mut(other).unwrap().insert(0, "New ");
            assert!(damage(&old, &d).is_none(), "in_cell: {in_cell}");
        }
    }

    /// A cross-reference in a table cell follows its destination: editing the destination's
    /// story repaints everything.
    #[test]
    fn a_cross_reference_in_a_cell_follows_its_destination() {
        let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..Default::default() });
        let lid = d.default_layer();
        let frame = Rect::new(72.0, 72.0, 300.0, 200.0);
        let (_, host) = d.add_text_frame(SpreadRef::Doc(0), frame, lid, "Host", ParaFormat::default()).unwrap();
        let (_, other) = d.add_text_frame(SpreadRef::Doc(1), frame, lid, "Title", ParaFormat::default()).unwrap();
        let target = d.story_mut(other).unwrap().insert_anchor(0, "Title");
        let mut table = designcraft_doc::Table::new(d.alloc(), 1, 1, 0, 0, 100.0);
        table.cells[0].text.insert_xref(0, designcraft_doc::CrossRef { target, ..Default::default() });
        d.story_mut(host).unwrap().insert_table(0, table);
        let old = d.clone();
        d.story_mut(other).unwrap().insert(5, "New ");
        assert!(damage(&old, &d).is_none());
    }

    /// Footnotes are numbered through the document in the order the stories start: moving a
    /// footnoted story past another renumbers that one, wherever it is.
    #[test]
    fn moving_a_footnoted_story_past_another_damages_everything() {
        let mut d = Document::new(&NewDocument { pages: 3, facing_pages: true, ..Default::default() });
        let lid = d.default_layer();
        assert_eq!(d.spreads[1].pages.len(), 2);
        let (left, right) = (d.spreads[1].pages[0].x, d.spreads[1].pages[1].x);
        // B is made first (its id sorts first), on the right page; A on the left page.
        let (_, b) =
            d.add_text_frame(SpreadRef::Doc(1), Rect::new(right + 72.0, 72.0, right + 300.0, 200.0), lid, "B", ParaFormat::default()).unwrap();
        let (fa, a) =
            d.add_text_frame(SpreadRef::Doc(1), Rect::new(left + 72.0, 72.0, left + 300.0, 200.0), lid, "A", ParaFormat::default()).unwrap();
        for sid in [a, b] {
            d.story_mut(sid).unwrap().insert_note(1, "note", ParaFormat::default()).unwrap();
        }
        assert_eq!(d.footnote_start(b), 2);
        // A moves onto B's page: now B comes first.
        let old = d.clone();
        d.item_mut(fa).unwrap().xf = designcraft_geom::Affine::translate((right - left, 0.0));
        assert_eq!(d.footnote_start(b), 1);
        assert!(damage(&old, &d).is_none());
        // Moving it within its page keeps the numbers: bounded damage.
        let old = d.clone();
        d.item_mut(fa).unwrap().xf = designcraft_geom::Affine::translate((right - left + 10.0, 0.0));
        assert!(damage(&old, &d).is_some());
    }

    /// Moving an object with a drop shadow or an outer glow damages where its effect was and is,
    /// and every pixel the move changes lies in that damage: the canvas repaints those regions,
    /// not the whole view.
    #[test]
    fn moving_an_object_with_a_shadow_or_glow_damages_its_effect_area() {
        for glow in [false, true] {
            let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
            let lid = d.default_layer();
            let id = ItemId(d.alloc());
            let mut it =
                Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(100.0, 100.0, 250.0, 200.0)));
            it.fill = designcraft_doc::Fill::swatch(designcraft_color::swatch::BLACK);
            if glow {
                let g = &mut it.effects.outer_glow;
                (g.on, g.color, g.opacity, g.size, g.spread) = (true, designcraft_color::swatch::BLACK.into(), 1.0, 30.0, 20.0);
            } else {
                let s = &mut it.effects.drop_shadow;
                (s.on, s.color, s.opacity, s.size, s.distance, s.spread) = (true, designcraft_color::swatch::BLACK.into(), 1.0, 20.0, 25.0, 30.0);
            }
            d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
            let old = d.clone();
            let it = d.item_mut(id).unwrap();
            it.path.transform(designcraft_geom::Affine::translate((60.0, 40.0)));
            let changed = changed_pixels_in_damage(&old, &d);
            assert!(changed.iter().any(|p| !Rect::new(98.0, 98.0, 312.0, 242.0).contains(*p)), "glow {glow}: the effect paints outside the object");
        }
        // A hardened glow on a scaled object: its growth is a dilation that grows with the item's
        // transform, so it reaches three times as far on the spread as the glow's size says.
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = d.default_layer();
        let id = ItemId(d.alloc());
        let mut it = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(50.0, 50.0, 90.0, 90.0)));
        it.xf = designcraft_geom::Affine::scale(3.0);
        it.fill = designcraft_doc::Fill::swatch(designcraft_color::swatch::BLACK);
        let g = &mut it.effects.outer_glow;
        (g.on, g.color, g.opacity, g.size, g.spread) = (true, designcraft_color::swatch::BLACK.into(), 1.0, 20.0, 100.0);
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        let old = d.clone();
        let it = d.item_mut(id).unwrap();
        it.xf = designcraft_geom::Affine::translate((60.0, 40.0)) * it.xf;
        // The square covers 150..270 before the move; its glow reaches 60 pt past that.
        let changed = changed_pixels_in_damage(&old, &d);
        assert!(changed.iter().any(|p| p.x < 110.0), "the hard glow grows with the object's scale");
        // An effect on an object inside a group is drawn through the group's transform: unbounded.
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = d.default_layer();
        let mut child =
            Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 9.0, 9.0)));
        child.effects.drop_shadow.on = true;
        let gid = ItemId(d.alloc());
        let mut group = Item::new(gid, lid, designcraft_doc::Shape::Group, Default::default());
        group.content = designcraft_doc::Content::Group { items: vec![Arc::new(child)] };
        d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
        let old = d.clone();
        d.item_mut(gid).unwrap().xf = designcraft_geom::Affine::scale(4.0);
        assert!(damage(&old, &d).is_none());
    }

    /// A stroke is drawn through its item's transform: a frame scaled up paints its stroke that
    /// much wider, and moving it damages all of it.
    #[test]
    fn moving_a_scaled_frame_damages_its_whole_stroke() {
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = d.default_layer();
        let id = ItemId(d.alloc());
        let mut it = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(50.0, 50.0, 125.0, 100.0)));
        it.xf = designcraft_geom::Affine::scale(2.0);
        it.stroke.swatch = designcraft_color::swatch::BLACK.into();
        it.stroke.weight = 20.0;
        it.stroke.align = designcraft_doc::StrokeAlign::Outside;
        it.effects.outer_glow.on = true;
        it.effects.outer_glow.size = 0.0;
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        let old = d.clone();
        let it = d.item_mut(id).unwrap();
        it.xf = designcraft_geom::Affine::translate((60.0, 40.0)) * it.xf;
        // The stroke reaches 40 pt past the frame's 100..250 × 100..200 outline on the spread.
        let changed = changed_pixels_in_damage(&old, &d);
        assert!(changed.iter().any(|p| p.x < 70.0), "the stroke paints its scaled width");
        // The same frame inside a group with a gradient feather: the child's stroke counts too.
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let mut child = old.spreads[0].items[0].as_ref().clone();
        child.effects = Default::default();
        child.id = ItemId(d.alloc());
        let gid = ItemId(d.alloc());
        let outline = designcraft_geom::shapes::rectangle(Rect::new(100.0, 100.0, 250.0, 200.0));
        let mut group = Item::new(gid, d.default_layer(), designcraft_doc::Shape::Group, outline);
        group.content = designcraft_doc::Content::Group { items: vec![Arc::new(child)] };
        let gf = &mut group.effects.gradient_feather;
        (gf.on, gf.start, gf.end) = (true, 1.0, 0.5);
        d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
        let old = d.clone();
        d.item_mut(gid).unwrap().xf = designcraft_geom::Affine::translate((60.0, 40.0));
        let changed = changed_pixels_in_damage(&old, &d);
        assert!(changed.iter().any(|p| p.x < 70.0), "the child's stroke paints its scaled width");
    }

    /// Text in a group paints its descenders below its frame, as a lone frame's do, and moving the
    /// group damages them where they were and where they are (#3193). The canvas passes its
    /// composition cache, which finds the text unchanged by the move, so only the group's own
    /// area covers its text.
    /// A turned text frame inside a group reaches the glyph allowance at its box's corners, which
    /// the turn swings outside a pad applied after the child's transform.
    #[test]
    fn a_turned_text_frame_in_a_group_damages_its_glyph_allowance_corners() {
        use designcraft_geom::{Affine, Point};
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = d.default_layer();
        let (f, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 200.0, 450.0, 400.0), lid, "gjpqy", ParaFormat::default()).unwrap();
        let turned = Affine::translate((150.0, 60.0)) * Affine::rotate(45f64.to_radians());
        d.item_mut(f).unwrap().xf = turned;
        let inner = d.item(f).unwrap().inner_bounds();
        let ink = turned.transform_rect_bbox(inner.inflate(GLYPH_OVERHANG, GLYPH_OVERHANG));
        let i = d.spreads[0].items.iter().position(|it| it.id == f).unwrap();
        let frame = Arc::make_mut(&mut d.spreads[0]).items.remove(i);
        let gid = ItemId(d.alloc());
        let mut group = Item::new(gid, lid, designcraft_doc::Shape::Group, Default::default());
        group.content = designcraft_doc::Content::Group { items: vec![frame] };
        d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
        let area = item_area(d.item(gid).unwrap()).expect("a group has a damaging area");
        for p in [Point::new(ink.x0, ink.y0), Point::new(ink.x1, ink.y0), Point::new(ink.x0, ink.y1), Point::new(ink.x1, ink.y1)] {
            assert!(area.contains(p), "the group's damage misses the glyph allowance at {p:?}");
        }
    }

    #[test]
    fn moving_a_group_damages_its_text_below_the_frame() {
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = d.default_layer();
        let text = "gjpqy gjpqy";
        let (f, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 200.0, 450.0, 400.0), lid, text, ParaFormat::default()).unwrap();
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |c| c.over.size = Some(48.0));
        // Fit Frame to Content: the frame ends at the baseline, the descenders below it.
        let baseline = designcraft_compose::Cache::new().get(&d, sid, None).frame(f).unwrap().lines[0].baseline;
        let bottom = baseline + 1.0;
        d.item_mut(f).unwrap().path = designcraft_geom::shapes::rectangle(Rect::new(100.0, 200.0, 450.0, bottom));
        let i = d.spreads[0].items.iter().position(|it| it.id == f).unwrap();
        let frame = Arc::make_mut(&mut d.spreads[0]).items.remove(i);
        let gid = ItemId(d.alloc());
        let mut group = Item::new(gid, lid, designcraft_doc::Shape::Group, Default::default());
        group.content = designcraft_doc::Content::Group { items: vec![frame] };
        d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
        // The canvas has composed the version it shows.
        let cache = designcraft_compose::Cache::new();
        let _ = cache.get(&d, sid, None);
        let old = d.clone();
        d.item_mut(gid).unwrap().xf = designcraft_geom::Affine::translate((0.0, -80.0));
        let dmg = damage_with(&old, &d, Some(&cache)).expect("bounded damage");
        let changed = changed_pixels_in(&old, &d, &dmg);
        assert!(changed.iter().any(|p| p.y > bottom), "the descenders paint below the frame");
    }

    /// The pixels a page render changes from `old` to `new`, each checked to lie in the damage.
    fn changed_pixels_in_damage(old: &Document, new: &Document) -> Vec<designcraft_geom::Point> {
        changed_pixels_in(old, new, &damage(old, new).expect("bounded damage"))
    }

    /// The pixels a page render changes from `old` to `new`, each checked to lie in `dmg`.
    fn changed_pixels_in(old: &Document, new: &Document, dmg: &[(SpreadRef, Rect)]) -> Vec<designcraft_geom::Point> {
        let cache = designcraft_compose::Cache::new();
        let mut r = crate::Renderer::new();
        r.threads = 0;
        let opts = crate::RenderOptions::default();
        let before = r.render_page(old, &cache, 0, 1.0, false, &opts).unwrap();
        let after = r.render_page(new, &cache, 0, 1.0, false, &opts).unwrap();
        let mut changed = Vec::new();
        for y in 0..before.height {
            for x in 0..before.width {
                if before.pixel(x, y) == after.pixel(x, y) {
                    continue;
                }
                let p = designcraft_geom::Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
                assert!(dmg.iter().any(|(_, r)| r.inflate(1.0, 1.0).contains(p)), "changed pixel {p:?} outside {dmg:?}");
                changed.push(p);
            }
        }
        changed
    }

    /// #3258: saving under a new name changes `doc.title` without touching spreads or stories;
    /// damage reports a full repaint so File Name variables on document and parent pages redraw.
    #[test]
    fn renaming_document_damages_canvas() {
        let mut d = Document::new(&NewDocument { pages: 1, title: "Untitled-1".into(), ..Default::default() });
        let old = d.clone();
        let cache = designcraft_compose::Cache::new();
        d.title = "CatalogEdition".into();
        assert!(damage(&old, &d).is_none());
        assert!(damage_with(&old, &d, Some(&cache)).is_none());
    }
}
