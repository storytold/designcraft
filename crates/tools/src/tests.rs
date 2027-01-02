use std::sync::Arc;

use designcraft_compose::Cache;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, Guide, Item, ItemId, Orientation, ParaFormat, Selection, Shape, SpreadRef, Stroke};
use designcraft_geom::shapes;
use designcraft_geom::{Point, Rect, Unit};

use super::*;

fn ctx<'a>(d: &'a Document, s: &'a Selection, c: &'a Cache, l: &'a CanvasLayout) -> ToolContext<'a> {
    ToolContext {
        doc: d,
        selection: s,
        cache: c,
        layout: l,
        zoom: 1.0,
        layer: d.default_layer(),
        snap: SnapView::OFF,
        unit: Unit::Points,
        stroke_in_front: false,
        loaded: None,
    }
}

#[test]
fn color_theme_tool_requests_a_palette_without_editing_the_image() {
    let mut d = Document::new(&NewDocument::default());
    let id = add_rect(&mut d, Rect::new(100.0, 100.0, 200.0, 200.0));
    d.item_mut(id).unwrap().content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: designcraft_doc::AssetId(1),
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
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let cx = ctx(&d, &s, &c, &l);
    let mut tool = create("colorTheme");
    assert_eq!(tool.id(), "colorTheme");
    assert_eq!(
        tool.pointer(&cx, &PointerEvent::new(PointerKind::Down, 150.0 + off.x, 150.0 + off.y)),
        vec![Action::Dialog("colorTheme".into(), serde_json::json!({"id":id.0}))]
    );
    assert!(tool.pointer(&cx, &PointerEvent::new(PointerKind::Up, 150.0 + off.x, 150.0 + off.y)).is_empty());
}

#[test]
fn frame_tool_drag_emits_begin_preview_commit() {
    let d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("rectangleFrame");
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 10.0, 10.0)).is_empty());
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 110.0, 60.0));
    assert!(matches!(&a[0], Action::Begin(_)));
    match &a[1] {
        Action::Preview(cmd, p) => {
            assert_eq!(cmd, "frame.create");
            assert_eq!(p["rect"], serde_json::json!([10.0, 10.0, 110.0, 60.0]));
            assert_eq!(p["content"], "graphic");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 110.0, 60.0)), vec![Action::Commit]);
}

/// While a frame is drawn, its size shows in the document's units, as InDesign's readout does
/// ("W: 6.08 cm" over "H: 6.08 cm" in Zero2Graphic's page layout tutorial, 0:43).
#[test]
fn frame_tool_readout_shows_the_size_in_the_document_units() {
    let mut d = Document::new(&NewDocument::default());
    d.settings.horizontal_units = Unit::Centimeters;
    d.settings.vertical_units = Unit::Centimeters;
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("rectangleFrame");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 10.0, 10.0));
    // 172.35 pt square: 6.08 cm.
    t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 182.35, 182.35));
    let texts: Vec<String> = t
        .overlays(&cx)
        .into_iter()
        .filter_map(|o| match o {
            Overlay::Measure { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(texts, vec!["W: 6.08 cm\nH: 6.08 cm".to_string()]);
}

/// The Line tool's readout measures the line as drawn: Shift makes it level, so it has no
/// height, wherever the pointer is.
#[test]
fn line_tool_readout_measures_the_line_as_drawn() {
    let mut d = Document::new(&NewDocument::default());
    d.settings.horizontal_units = Unit::Centimeters;
    d.settings.vertical_units = Unit::Centimeters;
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("line");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 10.0, 10.0));
    let mut drag = PointerEvent::new(PointerKind::Drag, 182.35, 15.0);
    drag.mods.shift = true;
    t.pointer(&cx, &drag);
    let texts: Vec<String> = t
        .overlays(&cx)
        .into_iter()
        .filter_map(|o| match o {
            Overlay::Measure { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(texts.len(), 1, "{texts:?}");
    assert_eq!(texts[0], "W: 6.08 cm\nH: 0 cm", "level, as drawn, not 5 pt down to the pointer");
}

#[test]
fn selection_click_and_marquee() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (fid, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 200.0, 200.0), lid, "x", ParaFormat::default()).unwrap();
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("selection");
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 150.0, 150.0));
    assert_eq!(a, vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [fid.0], "content": false}))]);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 150.0, 150.0));
    // Marquee from empty space.
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 20.0, 20.0));
    t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 300.0, 300.0));
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 300.0, 300.0));
    assert_eq!(a, vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [fid.0], "add": false}))]);
}

#[test]
fn resize_rect_modifiers() {
    let r = Rect::new(0.0, 0.0, 100.0, 50.0);
    assert_eq!(select::resize_rect(r, 4, designcraft_geom::Point::new(200.0, 80.0), Mods::default()), Rect::new(0.0, 0.0, 200.0, 80.0));
    let p = select::resize_rect(r, 4, designcraft_geom::Point::new(200.0, 60.0), Mods { shift: true, ..Default::default() });
    assert_eq!(p, Rect::new(0.0, 0.0, 200.0, 100.0));
    let c = select::resize_rect(r, 3, designcraft_geom::Point::new(150.0, 25.0), Mods { alt: true, ..Default::default() });
    assert_eq!(c, Rect::new(-50.0, 0.0, 150.0, 50.0));
}

#[test]
fn resize_side_shift_keeps_the_other_axis_centred() {
    let r = Rect::new(0.0, 0.0, 100.0, 50.0);
    let shift = Mods { shift: true, ..Default::default() };
    assert_eq!(select::resize_rect(r, 3, Point::new(150.0, 25.0), shift), Rect::new(0.0, -12.5, 150.0, 62.5));
    assert_eq!(select::resize_rect(r, 5, Point::new(50.0, 100.0), shift), Rect::new(-50.0, 0.0, 150.0, 100.0));
}

#[test]
fn resize_corner_alt_shift_scales_around_the_centre() {
    let r = Rect::new(0.0, 0.0, 100.0, 50.0);
    let mods = Mods { shift: true, alt: true, ..Default::default() };
    // From the centre the pointer is at 0.2 by 0.6; the larger factor drives and the corner stays on y = 40.
    assert_eq!(select::resize_rect(r, 4, Point::new(60.0, 40.0), mods), Rect::new(20.0, 10.0, 80.0, 40.0));
    assert_eq!(select::resize_rect(r, 0, Point::new(-50.0, 10.0), mods), Rect::new(-50.0, -25.0, 150.0, 75.0));
}

#[test]
fn resize_corner_alt_mirrors_the_opposite_side() {
    let r = Rect::new(0.0, 0.0, 100.0, 50.0);
    let alt = Mods { alt: true, ..Default::default() };
    assert_eq!(select::resize_rect(r, 0, Point::new(10.0, 5.0), alt), Rect::new(10.0, 5.0, 90.0, 45.0));
    assert_eq!(select::resize_rect(r, 4, Point::new(120.0, 60.0), alt), Rect::new(-20.0, -10.0, 120.0, 60.0));
}

#[test]
fn cmd_shift_click_overrides_parent_item() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    // On the parent's right page, which shows behind document page 1 (a right page).
    let px = d.parents[0].pages.last().unwrap().x;
    let (pid, _) =
        d.add_text_frame(SpreadRef::Parent(0), Rect::new(px + 100.0, 100.0, px + 200.0, 200.0), lid, "folio", ParaFormat::default()).unwrap();
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let x = d.spreads[0].pages[0].x + 150.0 + off.x;
    let mut t = create("selection");
    // A plain click doesn't reach parent items.
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, x, 150.0 + off.y));
    assert_eq!(a, vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": []}))]);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Up, x, 150.0 + off.y));
    let mut ev = PointerEvent::new(PointerKind::Down, x, 150.0 + off.y);
    ev.mods = Mods { cmd: true, shift: true, ..Default::default() };
    let a = t.pointer(&cx, &ev);
    assert_eq!(a, vec![Action::Exec("layout.overrideParentItems".into(), serde_json::json!({"page": 0, "ids": [pid.0]}))]);
}

/// Each Cmd-click selects the next object down under the pointer, then wraps to the front one;
/// a plain click still picks the front one.
#[test]
fn cmd_click_selects_the_object_behind_and_wraps() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut frame = |r: Rect| d.add_text_frame(SpreadRef::Doc(0), r, lid, "x", ParaFormat::default()).unwrap().0;
    let back = frame(Rect::new(100.0, 100.0, 300.0, 300.0));
    let middle = frame(Rect::new(120.0, 120.0, 280.0, 280.0));
    let front = frame(Rect::new(140.0, 140.0, 260.0, 260.0));
    frame(Rect::new(400.0, 400.0, 450.0, 450.0));
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let p = Point::new(200.0 + off.x, 200.0 + off.y);
    let cmd = Mods { cmd: true, ..Default::default() };
    let set = |id: ItemId| vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [id.0], "content": false}))];
    let mut t = create("selection");
    let mut sel = Selection::default();
    for want in [front, middle, back, front] {
        assert_eq!(click(&mut t, &ctx(&d, &sel, &c, &l), p, cmd), set(want));
        sel = Selection::items(vec![want]);
    }
    // Option+Cmd-click steps the other way, toward the front, and wraps to the back.
    let up = Mods { cmd: true, alt: true, ..Default::default() };
    for want in [back, middle, front, back] {
        assert_eq!(click(&mut t, &ctx(&d, &sel, &c, &l), p, up), set(want));
        sel = Selection::items(vec![want]);
    }
    // Selected elsewhere: the next Cmd-click starts again from the front.
    let elsewhere = Selection::items(vec![ItemId(u64::MAX)]);
    assert_eq!(click(&mut t, &ctx(&d, &elsewhere, &c, &l), p, cmd), set(front));
    // A plain click on the stack picks the front object, as before.
    let sel = Selection::items(vec![back]);
    assert_eq!(click(&mut t, &ctx(&d, &sel, &c, &l), p, Mods::default()), set(front));
    // Quick Cmd-clicks (a double click's second press) keep stepping back instead of
    // starting to edit the front frame's text.
    let sel = Selection::items(vec![front]);
    let mut press = PointerEvent::new(PointerKind::Down, p.x, p.y).with_mods(cmd);
    press.clicks = 2;
    assert_eq!(t.pointer(&ctx(&d, &sel, &c, &l), &press), set(middle));
    // So does a double click sent as such (scripts send one), and a plain one still does nothing.
    let double = PointerEvent::new(PointerKind::DoubleClick, p.x, p.y);
    assert_eq!(t.pointer(&ctx(&d, &sel, &c, &l), &double.with_mods(cmd)), set(middle));
    t.pointer(&ctx(&d, &sel, &c, &l), &PointerEvent::new(PointerKind::Up, p.x, p.y).with_mods(cmd));
    let mut t = create("selection");
    let sel = Selection::items(vec![back]);
    assert!(!t.pointer(&ctx(&d, &sel, &c, &l), &double).iter().any(|a| matches!(a, Action::Exec(id, _) if id == "selection.set")));
}

/// A click inside an unfilled rectangle with no content type selects the filled object behind
/// it, as if the rectangle were only its lines; a click on its edge still selects it.
#[test]
fn a_click_inside_an_empty_unfilled_frame_selects_the_object_behind() {
    let mut d = Document::new(&NewDocument::default());
    let filled = add_rect(&mut d, Rect::new(100.0, 100.0, 300.0, 300.0));
    d.item_mut(filled).unwrap().fill = designcraft_doc::Fill::swatch("[Black]");
    let empty = add_rect(&mut d, Rect::new(120.0, 120.0, 280.0, 280.0));
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let set = |id: ItemId| vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [id.0], "content": false}))];
    let mut t = create("selection");
    assert_eq!(click(&mut t, &ctx(&d, &s, &c, &l), Point::new(200.0 + off.x, 200.0 + off.y), Mods::default()), set(filled));
    assert_eq!(click(&mut t, &ctx(&d, &s, &c, &l), Point::new(120.0 + off.x, 200.0 + off.y), Mods::default()), set(empty));
}

/// A Cmd press on one of several selected objects steps behind only on release, so a Cmd-drag
/// still moves the whole selection.
#[test]
fn cmd_drag_on_a_multiple_selection_moves_it_all() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut frame = |r: Rect| d.add_text_frame(SpreadRef::Doc(0), r, lid, "x", ParaFormat::default()).unwrap().0;
    let back = frame(Rect::new(100.0, 100.0, 300.0, 300.0));
    let front = frame(Rect::new(140.0, 140.0, 260.0, 260.0));
    let other = frame(Rect::new(400.0, 400.0, 450.0, 450.0));
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let p = Point::new(200.0 + off.x, 200.0 + off.y);
    let cmd = Mods { cmd: true, ..Default::default() };
    let sel = Selection::items(vec![front, other]);
    let cx = ctx(&d, &sel, &c, &l);
    let sets = |a: &[Action]| a.iter().filter(|a| matches!(a, Action::Exec(id, _) if id == "selection.set")).count();

    let mut t = create("selection");
    let mut a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p.x, p.y).with_mods(cmd));
    a.extend(t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p.x + 40.0, p.y + 30.0).with_mods(cmd)));
    a.extend(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, p.x + 40.0, p.y + 30.0).with_mods(cmd)));
    assert_eq!(sets(&a), 0, "the drag keeps both selected: {a:?}");
    assert_eq!(a.last(), Some(&Action::Commit));

    // A Cmd-click without a drag steps into the stack, from the front.
    let a = click(&mut t, &cx, p, cmd);
    assert_eq!(a, vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [front.0], "content": false}))]);
    let sel = Selection::items(vec![front]);
    let a = click(&mut t, &ctx(&d, &sel, &c, &l), p, cmd);
    assert_eq!(a, vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [back.0], "content": false}))]);

    // A double click sent as such is a whole click, so on the selection it steps at once.
    let mut t = create("selection");
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, p.x, p.y).with_mods(cmd));
    assert_eq!(a, vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [front.0], "content": false}))]);
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, p.x, p.y).with_mods(cmd)).is_empty());
}

/// Cmd-click steps behind on a parent spread too.
#[test]
fn cmd_click_selects_the_object_behind_on_a_parent_spread() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let px = d.parents[0].pages.last().unwrap().x;
    let mut frame = |r: Rect| d.add_text_frame(SpreadRef::Parent(0), r, lid, "x", ParaFormat::default()).unwrap().0;
    let back = frame(Rect::new(px + 100.0, 100.0, px + 300.0, 300.0));
    let front = frame(Rect::new(px + 140.0, 140.0, px + 260.0, 260.0));
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, true));
    let off = l.xf(SpreadRef::Parent(0)).translation();
    let p = Point::new(px + 200.0 + off.x, 200.0 + off.y);
    let cmd = Mods { cmd: true, ..Default::default() };
    let set = |id: ItemId| vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [id.0], "content": false}))];
    let mut t = create("selection");
    let mut sel = Selection::default();
    for want in [front, back, front] {
        assert_eq!(click(&mut t, &ctx(&d, &sel, &c, &l), p, cmd), set(want));
        sel = Selection::items(vec![want]);
    }
    // A plain click and a Cmd-click read the same stack: a hidden parent item is in neither.
    d.item_mut(front).unwrap().hidden = true;
    let cx = ctx(&d, &sel, &c, &l);
    assert_eq!(cx.hit(p).map(|(_, id)| id), Some(back));
    assert_eq!(cx.hits(p), vec![back]);
    assert_eq!(click(&mut t, &cx, p, cmd), set(back));
}

/// What is drawn on the selection takes a Cmd press first: on a resize handle it resizes (a
/// Cmd-drag there scales the content), even with objects behind the handle.
#[test]
fn a_cmd_press_on_a_resize_handle_resizes() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut frame = |r: Rect| d.add_text_frame(SpreadRef::Doc(0), r, lid, "x", ParaFormat::default()).unwrap().0;
    frame(Rect::new(100.0, 100.0, 300.0, 300.0));
    let front = frame(Rect::new(140.0, 140.0, 260.0, 260.0));
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let sel = Selection::items(vec![front]);
    let corner = Point::new(260.0 + off.x, 260.0 + off.y);
    let mut t = create("selection");
    let a = t.pointer(
        &ctx(&d, &sel, &c, &l),
        &PointerEvent::new(PointerKind::Down, corner.x, corner.y).with_mods(Mods { cmd: true, ..Default::default() }),
    );
    assert_eq!(a, vec![Action::Begin("Resize".into())]);
}

#[test]
fn cmd_click_skips_hidden_objects() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut frame = |r: Rect| d.add_text_frame(SpreadRef::Doc(0), r, lid, "x", ParaFormat::default()).unwrap().0;
    let back = frame(Rect::new(100.0, 100.0, 300.0, 300.0));
    let hidden = frame(Rect::new(120.0, 120.0, 280.0, 280.0));
    let front = frame(Rect::new(140.0, 140.0, 260.0, 260.0));
    d.item_mut(hidden).unwrap().hidden = true;
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let p = Point::new(200.0 + off.x, 200.0 + off.y);
    let mut t = create("selection");
    let sel = Selection::items(vec![front]);
    let a = click(&mut t, &ctx(&d, &sel, &c, &l), p, Mods { cmd: true, ..Default::default() });
    assert_eq!(a, vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [back.0], "content": false}))]);
}

/// A parent page that overrode an item of its base and deleted the override hides it on the pages
/// that use it, so a click there finds nothing to override: the hit list is what the renderer
/// draws, and it looked only at the page's own overrides (#1469).
#[test]
fn an_item_a_parent_overrode_and_deleted_is_not_hit() {
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
    let lid = d.default_layer();
    let a = d.parents[0].id;
    let b = d.add_parent("B", "Opening", 1, 12.0, designcraft_doc::Margins::uniform(36.0));
    Arc::make_mut(&mut d.parents[1]).parent.as_mut().unwrap().based_on = Some(a);
    d.apply_parent(&[0], Some(b)).unwrap();
    let (a_item, _) = d.add_text_frame(SpreadRef::Parent(0), Rect::new(100.0, 100.0, 200.0, 200.0), lid, "a", ParaFormat::default()).unwrap();
    let hit = |d: &Document| {
        let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(d, false));
        let off = l.xf(SpreadRef::Doc(0)).translation();
        ctx(d, &s, &c, &l).hit_parent_on_page(Point::new(150.0 + off.x, 150.0 + off.y))
    };
    assert_eq!(hit(&d).map(|(_, id)| id), Some(a_item), "A's item shows through B and is hit");
    Arc::make_mut(&mut d.parents[1]).pages[0].overridden.push(a_item);
    assert_eq!(hit(&d), None, "removed on B: nothing there to hit");
}

/// On a page whose parent B is based on A, A's items are hit too, B's win where they overlap, and
/// nothing is hit when the page hides parent items.
#[test]
fn parent_hit_reaches_base_parent_items_topmost_first() {
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
    let lid = d.default_layer();
    let a = d.parents[0].id;
    let b = d.add_parent("B", "Opening", 1, 12.0, designcraft_doc::Margins::uniform(36.0));
    Arc::make_mut(&mut d.parents[1]).parent.as_mut().unwrap().based_on = Some(a);
    d.apply_parent(&[0], Some(b)).unwrap();
    let (a_item, _) = d.add_text_frame(SpreadRef::Parent(0), Rect::new(100.0, 100.0, 200.0, 200.0), lid, "a", ParaFormat::default()).unwrap();
    let (b_item, _) = d.add_text_frame(SpreadRef::Parent(1), Rect::new(150.0, 150.0, 250.0, 250.0), lid, "b", ParaFormat::default()).unwrap();
    let hit = |d: &Document, x: f64, y: f64| {
        let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(d, false));
        let off = l.xf(SpreadRef::Doc(0)).translation();
        ctx(d, &s, &c, &l).hit_parent_on_page(Point::new(x + off.x, y + off.y))
    };
    assert_eq!(hit(&d, 120.0, 120.0), Some((0, a_item)));
    assert_eq!(hit(&d, 175.0, 175.0), Some((0, b_item)), "B's item is drawn over A's");
    Arc::make_mut(&mut d.spreads[0]).pages[0].show_parent_items = false;
    assert_eq!(hit(&d, 120.0, 120.0), None);
}

/// While editing parent pages, a click doesn't pick items on a hidden or locked layer (#2221).
#[test]
fn parent_mode_hit_skips_hidden_and_locked_layers() {
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
    let lid = d.default_layer();
    let (id, _) = d.add_text_frame(SpreadRef::Parent(0), Rect::new(100.0, 100.0, 200.0, 200.0), lid, "a", ParaFormat::default()).unwrap();
    let hit = |d: &Document| {
        let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(d, true));
        let p = l.to_canvas(SpreadRef::Parent(0), Point::new(150.0, 150.0));
        ctx(d, &s, &c, &l).hit(p)
    };
    assert_eq!(hit(&d), Some((SpreadRef::Parent(0), id)));
    d.layer_mut(lid).unwrap().visible = false;
    assert_eq!(hit(&d), None, "hidden layer");
    d.layer_mut(lid).unwrap().visible = true;
    d.layer_mut(lid).unwrap().locked = true;
    assert_eq!(hit(&d), None, "locked layer");
}

#[test]
fn gradient_tool_drag_sets_the_vector() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (fid, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 300.0, 200.0), lid, "", ParaFormat::default()).unwrap();
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let mut t = create("gradientSwatch");
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 120.0 + off.x, 150.0 + off.y)), vec![Action::Begin("Gradient".into())]);
    // Shift snaps a slightly tilted drag to horizontal.
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 220.0 + off.x, 153.0 + off.y).with_mods(Mods { shift: true, ..Default::default() }));
    match &a[0] {
        Action::Preview(cmd, p) => {
            assert_eq!(cmd, "object.gradient");
            assert_eq!(p["ids"], serde_json::json!([fid.0]));
            assert_eq!(p["from"], serde_json::json!([120.0, 150.0]));
            let to = p["to"].as_array().unwrap();
            assert!((to[1].as_f64().unwrap() - 150.0).abs() < 1e-9, "{to:?}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 220.0 + off.x, 153.0 + off.y)), vec![Action::Commit]);
}

#[test]
fn gradient_tool_drag_follows_a_rotated_spread() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 300.0, 200.0), lid, "", ParaFormat::default()).unwrap();
    Arc::make_mut(&mut d.spreads[0]).pages[0].view_rotation = 1;
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let start = l.to_canvas(SpreadRef::Doc(0), Point::new(150.0, 150.0));
    let mut t = create("gradientSwatch");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, start.x, start.y));
    for shift in [false, true] {
        let ev = PointerEvent::new(PointerKind::Drag, start.x + 100.0, start.y).with_mods(Mods { shift, ..Default::default() });
        match &t.pointer(&cx, &ev)[0] {
            Action::Preview(_, p) => {
                let to: Vec<f64> = p["to"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
                let want = l.delta_to_spread(SpreadRef::Doc(0), Vec2::new(100.0, 0.0));
                assert!((to[0] - (150.0 + want.x)).abs() < 1e-6 && (to[1] - (150.0 + want.y)).abs() < 1e-6, "{to:?} want {want:?}");
                assert!((to[0] - 150.0).abs() > 1e-6 || (to[1] - 150.0).abs() > 1e-6);
                assert!((to[0] - 150.0).abs() < 1e-6, "{to:?}");
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn anchor_tools_emit_path_commands() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (fid, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 200.0, 200.0), lid, "", ParaFormat::default()).unwrap();
    let (s, c, l) = (Selection::items(vec![fid]), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let at = |x: f64, y: f64| (x + off.x, y + off.y);
    let ev = |k, (x, y): (f64, f64)| PointerEvent::new(k, x, y);
    let mut add = create("addAnchor");
    match &add.pointer(&cx, &ev(PointerKind::Down, at(150.0, 101.0)))[..] {
        [Action::Exec(cmd, p)] => {
            assert_eq!(cmd, "path.addAnchor");
            assert_eq!(p["at"], serde_json::json!([150.0, 101.0]));
        }
        other => panic!("{other:?}"),
    }
    assert!(add.pointer(&cx, &ev(PointerKind::Down, at(150.0, 150.0))).is_empty(), "inside, away from the edge");
    let mut del = create("deleteAnchor");
    assert_eq!(
        del.pointer(&cx, &ev(PointerKind::Down, at(200.0, 100.0))),
        vec![Action::Exec("path.deleteAnchor".into(), serde_json::json!({"id": fid.0, "subpath": 0, "anchor": 1}))]
    );
    // Convert: click toggles, drag pulls out handles.
    let mut conv = create("convertDirection");
    conv.pointer(&cx, &ev(PointerKind::Down, at(100.0, 100.0)));
    assert_eq!(
        conv.pointer(&cx, &ev(PointerKind::Up, at(100.0, 100.0))),
        vec![Action::Exec("path.convertAnchor".into(), serde_json::json!({"id": fid.0, "subpath": 0, "anchor": 0}))]
    );
    conv.pointer(&cx, &ev(PointerKind::Down, at(100.0, 100.0)));
    let a = conv.pointer(&cx, &ev(PointerKind::Drag, at(120.0, 90.0)));
    assert_eq!(a[0], Action::Begin("Convert Direction Point".into()));
    assert!(matches!(&a[1], Action::Preview(c, p) if c == "path.convertAnchor" && p["to"] == serde_json::json!([120.0, 90.0])));
    assert_eq!(conv.pointer(&cx, &ev(PointerKind::Up, at(120.0, 90.0))), vec![Action::Commit]);
}

#[test]
fn scissors_tool_cuts_where_clicked() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (fid, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 200.0, 200.0), lid, "", ParaFormat::default()).unwrap();
    let (s, c, l) = (Selection::items(vec![fid]), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let mut t = create("scissors");
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 150.0 + off.x, 100.0 + off.y));
    assert_eq!(a, vec![Action::Exec("path.split".into(), serde_json::json!({"id": fid.0, "at": [150.0, 100.0]}))]);
}

#[test]
fn pencil_draws_a_smooth_path() {
    let d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let mut t = create("pencil");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 100.0 + off.x, 100.0 + off.y));
    for i in 1..=90 {
        let a = (i as f64 * 2.0).to_radians();
        t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 100.0 + 50.0 * a.sin() + off.x, 100.0 + 50.0 * (1.0 - a.cos()) + off.y));
    }
    assert!(t.busy());
    // While drawing, the stroke so far is shown, in the colour of the layer it goes on.
    let layer = d.layer(cx.layer).unwrap().color;
    match &t.overlays(&cx)[..] {
        [crate::Overlay::Path { path, role, dashed: false }] => {
            assert_eq!(*role, crate::OverlayRole::Layer(layer));
            assert!(path.elements().len() > 40, "the stroke so far: {} points", path.elements().len());
            assert_eq!(path.elements()[0], designcraft_geom::PathEl::MoveTo(designcraft_geom::Point::new(100.0 + off.x, 100.0 + off.y)));
        }
        other => panic!("{other:?}"),
    }
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 150.0 + off.x, 150.0 + off.y));
    assert!(t.overlays(&cx).is_empty(), "the preview ends with the stroke");
    match &a[..] {
        [Action::Exec(cmd, p)] => {
            assert_eq!(cmd, "path.create");
            let n = p["anchors"].as_array().unwrap().len();
            assert!((3..30).contains(&n), "{n} anchors");
            assert_eq!(p["anchors"][0]["p"], serde_json::json!([100.0, 100.0]));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn zoom_tool_click_and_scrub() {
    let d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("zoom");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 100.0, 100.0));
    assert_eq!(
        t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 100.0, 100.0)),
        vec![Action::View(serde_json::json!({"zoomAt": [100.0, 100.0], "factor": 2.0}))]
    );
    // Dragging 150 px right zooms in by e, anchored at the press point; no click zoom after.
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 100.0, 100.0));
    match &t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 250.0, 100.0))[..] {
        [Action::View(v)] => {
            assert_eq!(v["zoomAt"], serde_json::json!([100.0, 100.0]));
            assert!((v["factor"].as_f64().unwrap() - std::f64::consts::E).abs() < 1e-9);
        }
        other => panic!("{other:?}"),
    }
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 250.0, 100.0)).is_empty());
}

#[test]
fn hand_tool_alt_press_power_zooms() {
    let d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("hand");
    let alt = Mods { alt: true, ..Default::default() };
    let phase = |a: Vec<Action>| match &a[..] {
        [Action::View(v)] => v["powerZoom"].as_str().unwrap_or("").to_string(),
        other => panic!("{other:?}"),
    };
    assert_eq!(phase(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 10.0, 10.0).with_mods(alt))), "start");
    assert_eq!(phase(t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 50.0, 60.0))), "move");
    assert_eq!(phase(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 50.0, 60.0))), "end");
    // A plain press pans as before.
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 10.0, 10.0));
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 10.0, 10.0)).is_empty());
}

#[test]
fn page_tool_selects_a_page_and_opens_page_size_on_double_click() {
    let d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let (x, y) = (200.0 + off.x + d.spreads[0].pages[0].x, 200.0 + off.y);
    let mut t = create("page");
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, x, y));
    assert_eq!(a, vec![Action::Exec("layout.selectPage".into(), serde_json::json!({"page": 1, "ids": []}))]);
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, x, y));
    assert_eq!(a, vec![Action::Dialog("cmd:layout.pageSize".into(), serde_json::json!({"pages": [1], "width": 612.0, "height": 792.0}))]);
    // The selected page shows its handles and its liquid page rule.
    let s = Selection { page: Some(0), ..Default::default() };
    let cx = ctx(&d, &s, &c, &l);
    let o = t.overlays(&cx);
    assert!(matches!(o.as_slice(), [Overlay::PageHandles(_), Overlay::Tag { text, .. }] if text == "Off"), "{o:?}");
}

#[test]
fn type_on_path_tool_targets_paths() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let id = designcraft_doc::ItemId(d.alloc());
    let mut it = designcraft_doc::Item::new(
        id,
        lid,
        designcraft_doc::Shape::GraphicLine,
        designcraft_geom::shapes::line(designcraft_geom::Point::new(100.0, 100.0), designcraft_geom::Point::new(300.0, 100.0)),
    );
    it.stroke = designcraft_doc::Stroke::default();
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let mut t = create("typeOnPath");
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 200.0 + off.x, 100.0 + off.y));
    assert_eq!(a, vec![Action::Exec("type.onPath".into(), serde_json::json!({"id": id.0})), Action::SwitchTool("type".into())]);
}

#[test]
fn vertical_type_tool_draws_vertical_frames() {
    let d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("verticalType");
    assert_eq!(t.id(), "verticalType");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 100.0, 100.0));
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 200.0, 300.0));
    let p = a.iter().find_map(|x| match x {
        Action::Preview(id, p) if id == "frame.create" => Some(p.clone()),
        _ => None,
    });
    assert_eq!(p.unwrap()["vertical"], true);
}

#[test]
fn turned_spread_maps_points_both_ways() {
    let mut d = Document::new(&NewDocument::default());
    std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].view_rotation = 1;
    let l = CanvasLayout::new(&d, false);
    let slot = l.slots[0];
    let b = d.spreads[0].bounds();
    assert!((slot.bounds.width() - b.height()).abs() < 1e-6);
    let p = designcraft_geom::Point::new(b.x0 + 10.0, b.y0 + 20.0);
    let c = slot.to_canvas(p);
    let back = slot.to_spread(c);
    assert!((back - p).hypot() < 1e-9);
    // A quarter turn clockwise: the spread's top-left lands at the canvas top-right.
    assert!((c.x - (slot.bounds.x1 - 20.0)).abs() < 1e-6 && (c.y - (slot.bounds.y0 + 10.0)).abs() < 1e-6, "{c:?} {:?}", slot.bounds);
    let (sr, sp) = l.spread_at(c).unwrap();
    assert_eq!(sr, SpreadRef::Doc(0));
    assert!((sp - p).hypot() < 1e-9);
    // A canvas drag rightwards is a drag down the spread.
    let dv = slot.delta_to_spread(designcraft_geom::Vec2::new(10.0, 0.0));
    assert!(dv.x.abs() < 1e-9 && (dv.y + 10.0).abs() < 1e-9 || (dv.y - 10.0).abs() < 1e-9, "{dv:?}");
}

#[test]
fn place_gun_click_places_into_frames_but_not_onto_lines() {
    let mut d = Document::new(&NewDocument::default());
    let frame = add_rect(&mut d, Rect::new(100.0, 100.0, 200.0, 200.0));
    let lid = d.default_layer();
    let line = ItemId(d.alloc());
    let mut it = Item::new(line, lid, Shape::GraphicLine, shapes::line(Point::new(100.0, 300.0), Point::new(300.0, 300.0)));
    it.stroke = Stroke::default();
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let click = |t: &mut Box<dyn Tool>, x: f64, y: f64| {
        t.pointer(&cx, &PointerEvent::new(PointerKind::Down, x + off.x, y + off.y));
        t.pointer(&cx, &PointerEvent::new(PointerKind::Up, x + off.x, y + off.y))
    };
    let mut t = create("placeGun");
    assert_eq!(click(&mut t, 150.0, 150.0), vec![Action::Exec("place.drop".into(), serde_json::json!({"frame": frame.0}))]);
    let a = click(&mut t, 200.0, 300.0);
    assert!(matches!(&a[..], [Action::Exec(cmd, p)] if cmd == "place.drop" && p.get("frame").is_none()), "{a:?}");
}

fn add_rect(doc: &mut Document, rect: Rect) -> ItemId {
    let layer = doc.default_layer();
    let id = ItemId(doc.alloc());
    let item = Item::new(id, layer, Shape::Rectangle, shapes::rectangle(rect));
    doc.insert_item(SpreadRef::Doc(0), item, None).unwrap();
    id
}

/// Dimensions on, ruler guides and the document grid off. Alignment is optional.
fn dims_ctx<'a>(d: &'a Document, s: &'a Selection, c: &'a Cache, l: &'a CanvasLayout, align: bool) -> ToolContext<'a> {
    let mut cx = ctx(d, s, c, l);
    cx.snap = SnapView::FACTORY;
    cx.snap.snap_to_guides = false;
    cx.snap.snap_to_document_grid = false;
    cx.snap.align_edges = align;
    cx.snap.align_centers = align;
    cx
}

fn spread_pt(l: &CanvasLayout, x: f64, y: f64) -> Point {
    l.to_canvas(SpreadRef::Doc(0), Point::new(x, y))
}

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4
}

fn guide_matches(overlays: &[Overlay], a: Point, b: Point) -> bool {
    overlays.iter().any(|o| match o {
        Overlay::Guide { a: ga, b: gb } => (near(*ga, a) && near(*gb, b)) || (near(*ga, b) && near(*gb, a)),
        _ => false,
    })
}

fn guide_list(overlays: &[Overlay]) -> String {
    overlays
        .iter()
        .filter_map(|o| match o {
            Overlay::Guide { a, b } => Some(format!("({:.4},{:.4})-({:.4},{:.4})", a.x, a.y, b.x, b.y)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[test]
fn shift_alt_resize_keeps_aspect_and_center() {
    // 100 by 50, center (150, 125), aspect 2. Corner handle, Shift and Alt.
    // The centered width is 160. Another item's side is 163, inside the zone.
    let mut doc = Document::new(&NewDocument::default());
    let moving = add_rect(&mut doc, Rect::new(100.0, 100.0, 200.0, 150.0));
    add_rect(&mut doc, Rect::new(400.0, 400.0, 563.0, 430.0));
    let sel = Selection::items(vec![moving]);
    let cache = Cache::new();
    let layout = CanvasLayout::new(&doc, false);
    let cx = dims_ctx(&doc, &sel, &cache, &layout, false);
    let mut t = create("selection");
    let mods = Mods { shift: true, alt: true, ..Mods::default() };
    let down = spread_pt(&layout, 200.0, 150.0);
    let drag = spread_pt(&layout, 230.0, 155.0);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, down.x, down.y).with_mods(mods));
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, drag.x, drag.y).with_mods(mods));
    let params = match &a[..] {
        [Action::Preview(cmd, p)] => {
            assert_eq!(cmd, "transform.resize");
            p
        }
        other => panic!("{other:?}"),
    };
    let to = params["to"].as_array().unwrap();
    let (x0, y0, x1, y1) = (to[0].as_f64().unwrap(), to[1].as_f64().unwrap(), to[2].as_f64().unwrap(), to[3].as_f64().unwrap());
    let (w, h) = (x1 - x0, y1 - y0);
    let (cx0, cy0) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    assert!((cx0 - 150.0).abs() < 1e-4 && (cy0 - 125.0).abs() < 1e-4, "center walked to ({cx0}, {cy0}) rect {to:?}");
    assert!((w / h - 2.0).abs() < 1e-4, "aspect {} rect {to:?}", w / h);
    assert!((w - 163.0).abs() < 1e-4, "driving length {w}, want the matched 163, not twice the correction");
}

#[test]
fn line_length_keeps_the_crossed_guide() {
    // Diagonal from (100, 100) to (180, 140). Length is about 89.44, near a 92 side.
    // Endpoint y is 2 pt from the other item's top, so Y is a position snap and X is the length.
    let mut doc = Document::new(&NewDocument::default());
    add_rect(&mut doc, Rect::new(400.0, 142.0, 492.0, 180.0));
    let sel = Selection::default();
    let cache = Cache::new();
    let layout = CanvasLayout::new(&doc, false);
    let cx = dims_ctx(&doc, &sel, &cache, &layout, true);
    let mut t = create("line");
    let a = spread_pt(&layout, 100.0, 100.0);
    let b = spread_pt(&layout, 180.0, 140.0);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, a.x, a.y));
    let actions = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, b.x, b.y));
    let params = actions
        .iter()
        .find_map(|act| match act {
            Action::Preview(cmd, p) if cmd == "line.create" => Some(p),
            _ => None,
        })
        .unwrap();
    let end = params["b"].as_array().unwrap();
    let (bx, by) = (end[0].as_f64().unwrap(), end[1].as_f64().unwrap());
    let len = 80.0_f64.hypot(40.0);
    let target = 92.0_f64;
    let dy = 142.0 - 100.0;
    // Y stays on the guide. X is solved so the segment length is 92, not by adding the difference to x.
    let remain = target * target - dy * dy;
    let expect_x = 100.0 + remain.sqrt();
    assert!((by - 142.0).abs() < 1e-4, "endpoint y {by} left the guide at 142 (x {bx})");
    assert!((bx - expect_x).abs() < 1e-4, "endpoint x {bx}, want {expect_x}");
    let got = (bx - 100.0).hypot(by - 100.0);
    assert!((got - target).abs() < 1e-4, "length {got}, raw was {len}");
    assert!((bx - (180.0 + (target - len))).abs() > 0.1, "x still took the raw length difference");
}

#[test]
fn stroked_move_aligns_visible_edges() {
    // 2 pt centered strokes. The other path ends at 70, so its visible edge is 71.
    // A geometric move would land the path on 71. The visible edge must land there instead.
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let stroke = Stroke { weight: 2.0, ..Stroke::default() };
    let make = |doc: &mut Document, rect: Rect| {
        let id = ItemId(doc.alloc());
        let mut item = Item::new(id, layer, Shape::Rectangle, shapes::rectangle(rect));
        item.stroke = stroke.clone();
        doc.insert_item(SpreadRef::Doc(0), item, None).unwrap();
        id
    };
    let _other = make(&mut doc, Rect::new(40.0, 100.0, 70.0, 140.0));
    let moving = make(&mut doc, Rect::new(100.0, 100.0, 160.0, 140.0));
    let sel = Selection::items(vec![moving]);
    let cache = Cache::new();
    let layout = CanvasLayout::new(&doc, false);
    let cx = dims_ctx(&doc, &sel, &cache, &layout, true);
    let mut t = create("selection");
    let down = spread_pt(&layout, 130.0, 120.0);
    let drag = spread_pt(&layout, 103.0, 120.0);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, down.x, down.y));
    let actions = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, drag.x, drag.y));
    let dx = match actions.last() {
        Some(Action::Preview(cmd, p)) => {
            assert_eq!(cmd, "transform.move");
            p["dx"].as_f64().unwrap()
        }
        other => panic!("{other:?}"),
    };
    assert!((dx - -28.0).abs() < 1e-4, "dx {dx}, want -28 so the visible edge meets 71");
}

#[test]
fn vertical_line_length_matches_along_the_segment() {
    // Vertical, length 80, near a 84 side. The match must move y, not add 4 to x.
    let mut doc = Document::new(&NewDocument::default());
    add_rect(&mut doc, Rect::new(400.0, 400.0, 450.0, 484.0));
    let sel = Selection::default();
    let cache = Cache::new();
    let layout = CanvasLayout::new(&doc, false);
    let cx = dims_ctx(&doc, &sel, &cache, &layout, false);
    let mut t = create("line");
    let a = spread_pt(&layout, 100.0, 100.0);
    let b = spread_pt(&layout, 100.0, 180.0);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, a.x, a.y));
    let actions = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, b.x, b.y));
    let params = actions
        .iter()
        .find_map(|act| match act {
            Action::Preview(cmd, p) if cmd == "line.create" => Some(p),
            _ => None,
        })
        .unwrap();
    let end = params["b"].as_array().unwrap();
    let (bx, by) = (end[0].as_f64().unwrap(), end[1].as_f64().unwrap());
    assert!((bx - 100.0).abs() < 1e-4, "x moved to {bx}");
    assert!((by - 184.0).abs() < 1e-4, "y {by}, want 184");
    let xf = layout.xf(SpreadRef::Doc(0));
    let seg = (xf * Point::new(100.0, 100.0), xf * Point::new(100.0, 184.0));
    let overlays = t.overlays(&cx);
    assert!(guide_matches(&overlays, seg.0, seg.1), "guide is not the segment [{}]", guide_list(&overlays));
}

#[test]
fn shift_frame_stays_square_on_the_driving_guide() {
    // Pointer dx is larger, so x drives. The square's right edge is 3 pt from the guide at 203.
    // Y must follow that snapped size, not stay at the unconstrained square.
    let mut doc = Document::new(&NewDocument::default());
    doc.settings.baseline_grid.increment = 0.0;
    Arc::make_mut(&mut doc.spreads[0]).pages[0].guides.push(Guide {
        orientation: Orientation::Vertical,
        position: 203.0,
        spread: true,
        locked: false,
        layer: None,
        liquid: false,
    });
    let sel = Selection::default();
    let cache = Cache::new();
    let layout = CanvasLayout::new(&doc, false);
    let mut cx = ctx(&doc, &sel, &cache, &layout);
    cx.snap = SnapView::FACTORY;
    cx.snap.snap_to_document_grid = false;
    cx.snap.smart_dimensions = false;
    let mut t = create("rectangle");
    let mods = Mods { shift: true, ..Mods::default() };
    let a = spread_pt(&layout, 120.0, 120.0);
    let b = spread_pt(&layout, 200.0, 150.0);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, a.x, a.y).with_mods(mods));
    let actions = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, b.x, b.y).with_mods(mods));
    let rect = actions
        .iter()
        .find_map(|act| match act {
            Action::Preview(cmd, p) if cmd == "frame.create" => p["rect"].as_array(),
            _ => None,
        })
        .unwrap();
    let (x0, y0, x1, y1) = (rect[0].as_f64().unwrap(), rect[1].as_f64().unwrap(), rect[2].as_f64().unwrap(), rect[3].as_f64().unwrap());
    assert!((x1 - 203.0).abs() < 1e-4, "driving edge {x1} left the guide");
    assert!((y1 - y0 - (x1 - x0)).abs() < 1e-4, "not square: {x0} {y0} {x1} {y1}");
    assert!((y1 - 203.0).abs() < 1e-4, "other edge {y1} did not follow the snapped size");
}

#[test]
fn drag_onto_the_next_spread_snaps_to_that_guide() {
    // The origin spread has a guide 4 pt from the unsnapped top. The destination guide is 2 pt away.
    // Snapping on the origin would move by 4. Snapping under the pointer moves by 2.
    let mut doc = Document::new(&NewDocument { pages: 2, facing_pages: false, ..NewDocument::default() });
    doc.settings.baseline_grid.increment = 0.0;
    let id = add_rect(&mut doc, Rect::new(100.0, 100.0, 160.0, 140.0));
    let guide = |position: f64| Guide { orientation: Orientation::Horizontal, position, spread: true, locked: false, layer: None, liquid: false };
    Arc::make_mut(&mut doc.spreads[1]).pages[0].guides.push(guide(52.0));
    let sel = Selection::items(vec![id]);
    let cache = Cache::new();
    let layout = CanvasLayout::new(&doc, false);
    assert_eq!(layout.slots.len(), 2);
    let item = Rect::new(100.0, 100.0, 160.0, 140.0);
    let raw_top = 50.0;
    let corner0 = layout.to_canvas(SpreadRef::Doc(0), Point::new(item.x0, item.y0));
    let corner_raw = layout.to_canvas(SpreadRef::Doc(1), Point::new(item.x0, raw_top));
    let travel = designcraft_geom::Vec2::new(corner_raw.x - corner0.x, corner_raw.y - corner0.y);
    let origin_top = item.y0 + layout.delta_to_spread(SpreadRef::Doc(0), travel).y;
    Arc::make_mut(&mut doc.spreads[0]).pages[0].guides.push(guide(origin_top - 4.0));
    let mut cx = ctx(&doc, &sel, &cache, &layout);
    cx.snap = SnapView::FACTORY;
    cx.snap.snap_to_document_grid = false;
    let down = layout.to_canvas(SpreadRef::Doc(0), item.center());
    let drag_at = Point::new(down.x + (corner_raw.x - corner0.x), down.y + (corner_raw.y - corner0.y));
    let mut t = create("selection");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, down.x, down.y));
    let actions = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, drag_at.x, drag_at.y));
    let params = match actions.last() {
        Some(Action::Preview(cmd, p)) => {
            assert_eq!(cmd, "transform.move");
            p
        }
        other => panic!("{other:?}"),
    };
    let dy = params["dy"].as_f64().unwrap();
    assert_eq!(params["toSpread"], spread_json(SpreadRef::Doc(1)));
    assert!((dy - (52.0 - item.y0)).abs() < 1e-3, "dy {dy}, origin snap would not land on 52");
}

#[test]
fn dimension_guide_lies_on_the_committed_side() {
    let mut problems = Vec::new();

    // Centered scale. Width 120 grows to the matched 123, so each side moves 1.5, not 3.
    let mut doc = Document::new(&NewDocument::default());
    let moving = add_rect(&mut doc, Rect::new(100.0, 100.0, 200.0, 160.0));
    add_rect(&mut doc, Rect::new(400.0, 400.0, 523.0, 440.0));
    let sel = Selection::items(vec![moving]);
    let cache = Cache::new();
    let layout = CanvasLayout::new(&doc, false);
    let cx = dims_ctx(&doc, &sel, &cache, &layout, false);
    let mut t = create("scale");
    let center = spread_pt(&layout, 150.0, 130.0);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, center.x + 50.0, center.y + 30.0));
    let drag = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, center.x + 60.0, center.y + 40.0));
    let (sx, sy) = match &drag[..] {
        [Action::Preview(cmd, p)] => {
            assert_eq!(cmd, "transform.scale");
            (p["sx"].as_f64().unwrap(), p["sy"].as_f64().unwrap())
        }
        other => panic!("{other:?}"),
    };
    let committed = Rect::new(150.0 - 50.0 * sx.abs(), 130.0 - 30.0 * sy.abs(), 150.0 + 50.0 * sx.abs(), 130.0 + 30.0 * sy.abs());
    let xf = layout.xf(SpreadRef::Doc(0));
    let bottom = (xf * Point::new(committed.x0, committed.y1), xf * Point::new(committed.x1, committed.y1));
    let overlays = t.overlays(&cx);
    let scale_guides = overlays.iter().filter(|o| matches!(o, Overlay::Guide { .. })).count();
    if scale_guides != 1 || !guide_matches(&overlays, bottom.0, bottom.1) {
        problems.push(format!(
            "scale guide is not on the committed bottom ({:.4},{:.4})-({:.4},{:.4}), sx {sx} sy {sy}, {scale_guides} guides [{}]",
            bottom.0.x,
            bottom.0.y,
            bottom.1.x,
            bottom.1.y,
            guide_list(&overlays)
        ));
    }

    // Shift resize. Width snaps 130 to 133, then the height follows the aspect and the bottom moves.
    let mut doc = Document::new(&NewDocument::default());
    let moving = add_rect(&mut doc, Rect::new(100.0, 100.0, 200.0, 150.0));
    add_rect(&mut doc, Rect::new(400.0, 400.0, 533.0, 430.0));
    let sel = Selection::items(vec![moving]);
    let cache = Cache::new();
    let layout = CanvasLayout::new(&doc, false);
    let cx = dims_ctx(&doc, &sel, &cache, &layout, false);
    let mut t = create("selection");
    let mods = Mods { shift: true, ..Mods::default() };
    let down = spread_pt(&layout, 200.0, 150.0);
    let drag_at = spread_pt(&layout, 230.0, 155.0);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, down.x, down.y));
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, drag_at.x, drag_at.y).with_mods(mods));
    let to = match &a[..] {
        [Action::Preview(cmd, p)] => {
            assert_eq!(cmd, "transform.resize");
            p["to"].as_array().unwrap()
        }
        other => panic!("{other:?}"),
    };
    let rect = Rect::new(to[0].as_f64().unwrap(), to[1].as_f64().unwrap(), to[2].as_f64().unwrap(), to[3].as_f64().unwrap());
    let xf = layout.xf(SpreadRef::Doc(0));
    let y = rect.y0.max(rect.y1);
    let (x0, x1) = (rect.x0.min(rect.x1), rect.x0.max(rect.x1));
    let side = (xf * Point::new(x0, y), xf * Point::new(x1, y));
    let overlays = t.overlays(&cx);
    let shift_guides = overlays.iter().filter(|o| matches!(o, Overlay::Guide { .. })).count();
    if shift_guides != 1 || !guide_matches(&overlays, side.0, side.1) {
        problems.push(format!(
            "shift guide is not on the committed side ({:.4},{:.4})-({:.4},{:.4}), rect {to:?}, {shift_guides} guides [{}]",
            side.0.x,
            side.0.y,
            side.1.x,
            side.1.y,
            guide_list(&overlays)
        ));
    }
    assert!(problems.is_empty(), "{}", problems.join(" | "));
}

#[test]
fn rotation_drag_lands_on_the_other_angle() {
    // Reference starts at 10. A raw command delta of 18 would show 28.
    // The other item is at 30, so the composed preview delta is 20, not 30.
    let mut doc = Document::new(&NewDocument::default());
    let moving = add_rotated(&mut doc, Rect::new(100.0, 100.0, 180.0, 140.0), 10.0);
    add_rotated(&mut doc, Rect::new(300.0, 80.0, 380.0, 140.0), 30.0);
    let sel = Selection::items(vec![moving]);
    let cache = Cache::new();
    let layout = CanvasLayout::new(&doc, false);
    let cx = dims_ctx(&doc, &sel, &cache, &layout, false);
    let center = cx.selection_bounds().unwrap().center();
    let radius = 80.0;
    let down = Point::new(center.x + radius, center.y);
    let aim = (-18.0_f64).to_radians();
    let drag_at = Point::new(center.x + radius * aim.cos(), center.y + radius * aim.sin());
    let raw_command = -((drag_at - center).atan2() - (down - center).atan2()).to_degrees();
    assert!((raw_command - 18.0).abs() < 1e-6, "unsnapped command {raw_command}");
    let mut t = create("rotate");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, down.x, down.y));
    let actions = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, drag_at.x, drag_at.y));
    let angle = match &actions[..] {
        [Action::Preview(cmd, p)] => {
            assert_eq!(cmd, "transform.rotate");
            p["angle"].as_f64().unwrap()
        }
        other => panic!("{other:?}"),
    };
    assert!((angle - 20.0).abs() < 1e-4, "preview angle {angle}, want 20");
}

fn add_rotated(doc: &mut Document, rect: Rect, degrees: f64) -> ItemId {
    let layer = doc.default_layer();
    let id = ItemId(doc.alloc());
    let mut item = Item::new(id, layer, Shape::Rectangle, shapes::rectangle(rect));
    item.xf = designcraft_geom::Affine::rotate((-degrees).to_radians());
    doc.insert_item(SpreadRef::Doc(0), item, None).unwrap();
    id
}

#[test]
fn pen_click_snaps_to_a_guide() {
    let mut d = Document::new(&NewDocument::default());
    Arc::make_mut(&mut d.spreads[0]).pages[0].guides.push(Guide {
        orientation: Orientation::Vertical,
        position: 100.0,
        spread: true,
        locked: false,
        layer: None,
        liquid: false,
    });
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let mut cx = ctx(&d, &s, &c, &l);
    cx.snap = SnapView::FACTORY;
    let mut t = create("pen");
    let click = |t: &mut Box<dyn Tool>, cx: &ToolContext, x: f64, y: f64| {
        t.pointer(cx, &PointerEvent::new(PointerKind::Down, x, y));
        t.pointer(cx, &PointerEvent::new(PointerKind::Up, x, y))
    };
    assert!(click(&mut t, &cx, 102.0, 80.0).is_empty());
    let up = click(&mut t, &cx, 180.0, 80.0);
    let Action::Exec(cmd, p) = &up[0] else {
        panic!("expected path.create, got {up:?}");
    };
    assert_eq!(cmd, "path.create");
    let x = p["anchors"][0]["p"][0].as_f64().unwrap();
    assert!((x - 100.0).abs() < 1e-6, "anchor x {x}");
}

/// #1438: dragging a smooth point shows the segment it shapes under the pointer (from the
/// previous anchor's out handle to the new anchor's in handle), and after a smooth point the
/// rubber band to the pointer curves out of its direction line; a corner keeps the straight one.
#[test]
fn pen_previews_the_curve_while_dragging_and_after_a_smooth_point() {
    use designcraft_geom::{BezPath, PathEl};
    let d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let (sr, _) = cx.layout.spread_at(Point::new(100.0, 100.0)).expect("the page is under the pointer");
    let xf = cx.layout.xf(sr);
    let sp = |x: f64, y: f64| cx.layout.to_spread(sr, Point::new(x, y));
    let near = |a: Point, b: Point| (a - b).hypot() < 1e-6;
    let paths = |t: &dyn Tool, dashed: bool| -> Vec<BezPath> {
        t.overlays(&cx)
            .into_iter()
            .filter_map(|o| match o {
                Overlay::Path { path, dashed: d, .. } if d == dashed => Some(path),
                _ => None,
            })
            .collect()
    };
    let mut t = create("pen");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 100.0, 100.0));
    t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 100.0, 100.0));
    // A corner's rubber band is a straight line: no curve.
    t.pointer(&cx, &PointerEvent::new(PointerKind::Move, 150.0, 120.0));
    assert!(paths(&*t, true).is_empty() && paths(&*t, false).is_empty(), "a corner's rubber band is a line");
    // Dragging the second anchor out: the segment from the first anchor is previewed live.
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 200.0, 100.0));
    t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 230.0, 130.0));
    let [p] = &paths(&*t, false)[..] else { panic!("one solid curve preview: {:?}", t.overlays(&cx)) };
    let in_handle = sp(200.0, 100.0) - (sp(230.0, 130.0) - sp(200.0, 100.0));
    match p.elements() {
        [PathEl::MoveTo(a), PathEl::CurveTo(c1, c2, b)] => {
            assert!(near(*a, xf * sp(100.0, 100.0)) && near(*c1, xf * sp(100.0, 100.0)), "from the corner, whose out handle is itself: {a:?} {c1:?}");
            assert!(near(*c2, xf * in_handle) && near(*b, xf * sp(200.0, 100.0)), "to the dragged anchor by its in handle: {c2:?} {b:?}");
        }
        other => panic!("{other:?}"),
    }
    // Let go: the anchor is committed and the segment preview goes; the rubber band now curves
    // out of the smooth point's direction line towards the pointer.
    let up = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 230.0, 130.0));
    assert!(matches!(&up[..], [Action::Exec(cmd, _)] if cmd == "path.create"), "{up:?}");
    assert!(paths(&*t, false).is_empty(), "no segment preview once let go");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Move, 300.0, 100.0));
    let [band] = &paths(&*t, true)[..] else { panic!("a curved rubber band: {:?}", t.overlays(&cx)) };
    match band.elements() {
        [PathEl::MoveTo(a), PathEl::CurveTo(c1, c2, b)] => {
            assert!(near(*a, xf * sp(200.0, 100.0)) && near(*c1, xf * sp(230.0, 130.0)), "{a:?} {c1:?}");
            assert!(near(*c2, Point::new(300.0, 100.0)) && near(*b, Point::new(300.0, 100.0)), "{c2:?} {b:?}");
        }
        other => panic!("{other:?}"),
    }
}

/// A text frame with overset text (selected), an empty frame and a threaded pair x → y, on page 1.
struct ThreadDoc {
    d: Document,
    l: CanvasLayout,
    s: Selection,
    c: Cache,
    /// The selected text frame.
    a: ItemId,
    /// An empty (unassigned) frame.
    e: ItemId,
    x: ItemId,
    y: ItemId,
}

fn thread_doc() -> ThreadDoc {
    let mut d = Document::new(&NewDocument { pages: 2, ..Default::default() });
    let lid = d.default_layer();
    let (a, _) = d
        .add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 250.0, 160.0), lid, &"Words flow on. ".repeat(40), ParaFormat::default())
        .unwrap();
    let e = ItemId(d.alloc());
    d.insert_item(SpreadRef::Doc(0), Item::new(e, lid, Shape::Rectangle, shapes::rectangle(Rect::new(100.0, 400.0, 250.0, 500.0))), None).unwrap();
    let (x, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(300.0, 100.0, 450.0, 160.0), lid, "x", ParaFormat::default()).unwrap();
    let (y, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(300.0, 400.0, 450.0, 500.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(x, y).unwrap();
    let l = CanvasLayout::new(&d, false);
    ThreadDoc { s: Selection::items(vec![a]), c: Cache::new(), l, d, a, e, x, y }
}

impl ThreadDoc {
    fn cx(&self) -> ToolContext<'_> {
        ctx(&self.d, &self.s, &self.c, &self.l)
    }
    /// Canvas point of a spread-0 point.
    fn at(&self, x: f64, y: f64) -> Point {
        self.l.to_canvas(SpreadRef::Doc(0), Point::new(x, y))
    }
    fn port(&self, id: ItemId, out: bool) -> Point {
        thread::port_center(&self.d, &self.l, id, out, 1.0).unwrap()
    }
}

fn click(t: &mut Box<dyn Tool>, cx: &ToolContext, p: Point, mods: Mods) -> Vec<Action> {
    let mut v = t.pointer(cx, &PointerEvent::new(PointerKind::Down, p.x, p.y).with_mods(mods));
    v.extend(t.pointer(cx, &PointerEvent::new(PointerKind::Up, p.x, p.y).with_mods(mods)));
    v
}

fn thread_exec(p: serde_json::Value) -> Vec<Action> {
    vec![Action::Exec("text.thread".into(), p)]
}

#[test]
fn out_port_loads_text_and_a_click_threads_an_empty_frame() {
    let td = thread_doc();
    let cx = td.cx();
    let mut t = create("selection");
    let port = td.port(td.a, true);
    // The out port sits on the right edge, 12 px above the bottom-right corner.
    assert!((port - td.at(250.0, 148.0)).hypot() < 1e-9, "{port:?}");
    // A press just off the port's centre still loads (any zoom: tolerance is in pixels).
    assert!(click(&mut t, &cx, port + designcraft_geom::Vec2::new(3.0, -3.0), Mods::default()).is_empty());
    assert_eq!(t.cursor(&cx, td.at(500.0, 700.0), Mods::default()), Cursor::LoadedText);
    let over_e = td.at(175.0, 450.0);
    assert_eq!(t.cursor(&cx, over_e, Mods::default()), Cursor::ThreadLink);
    // A frame something already threads into can't join; neither can the loaded frame itself.
    assert_eq!(t.cursor(&cx, td.at(375.0, 450.0), Mods::default()), Cursor::NotAllowed);
    assert_eq!(t.cursor(&cx, td.at(175.0, 130.0), Mods::default()), Cursor::LoadedText);
    assert_eq!(click(&mut t, &cx, over_e, Mods::default()), thread_exec(serde_json::json!({"from": td.a.0, "to": td.e.0})));
    // Unloaded again: the cursor and clicks are back to normal.
    assert_eq!(t.cursor(&cx, over_e, Mods::default()), Cursor::Arrow);
}

#[test]
fn ports_hit_at_any_zoom() {
    let td = thread_doc();
    let mut cx = td.cx();
    cx.zoom = 4.0;
    let port = thread::port_center(&td.d, &td.l, td.a, false, 4.0).unwrap();
    assert!((port - td.at(100.0, 100.0 + 14.5 / 4.0)).hypot() < 1e-9);
    assert_eq!(thread::port_at(&cx, port + designcraft_geom::Vec2::new(1.5, 1.5)), Some((td.a, false)));
    assert_eq!(thread::port_at(&cx, port + designcraft_geom::Vec2::new(4.0, 0.0)), None, "8 screen px away at 4×");
}

#[test]
fn loaded_click_on_empty_page_makes_a_column_frame() {
    let td = thread_doc();
    let cx = td.cx();
    let mut t = create("selection");
    click(&mut t, &cx, td.port(td.a, true), Mods::default());
    let col = td.d.spreads[0].pages[0].column_rects()[0];
    let a = click(&mut t, &cx, td.at(200.0, 600.0), Mods::default());
    assert_eq!(a, thread_exec(serde_json::json!({"from": td.a.0, "rect": [col.x0, 600.0, col.x1, col.y1], "spread": {"kind": "doc", "index": 0}})));
}

#[test]
fn loaded_drag_makes_a_frame_of_that_size_and_shift_autoflows() {
    let td = thread_doc();
    let cx = td.cx();
    let mut t = create("selection");
    click(&mut t, &cx, td.port(td.a, true), Mods::default());
    let (p0, p1) = (td.at(320.0, 560.0), td.at(470.0, 700.0));
    let shift = Mods { shift: true, ..Default::default() };
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p0.x, p0.y).with_mods(shift)).is_empty());
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p1.x, p1.y).with_mods(shift)).is_empty());
    assert_eq!(t.overlays(&cx), vec![Overlay::Marquee(Rect::from_points(p0, p1))]);
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, p1.x, p1.y).with_mods(shift));
    assert_eq!(
        a,
        thread_exec(
            serde_json::json!({"from": td.a.0, "rect": [320.0, 560.0, 470.0, 700.0], "spread": {"kind": "doc", "index": 0}, "autoflow": true})
        )
    );
    assert_eq!(t.cursor(&cx, td.at(500.0, 700.0), Mods::default()), Cursor::Arrow, "autoflow unloads");
}

#[test]
fn loaded_drag_snaps_like_frame_drawing() {
    let td = thread_doc();
    let cx = ToolContext { snap: SnapView::FACTORY, ..td.cx() };
    let mut t = create("selection");
    click(&mut t, &cx, td.port(td.a, true), Mods::default());
    let col = td.d.spreads[0].pages[0].column_rects()[0];
    // Press and release a point or two inside the column's edges: both sides snap to them.
    let (p0, p1) = (td.at(col.x0 + 1.5, 560.0), td.at(col.x1 - 2.0, 650.0));
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p0.x, p0.y));
    t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p1.x, p1.y));
    let Some(Overlay::Marquee(m)) = t.overlays(&cx).first().cloned() else { panic!("no marquee") };
    assert!((m.x0 - td.at(col.x0, 0.0).x).abs() < 1e-9 && (m.x1 - td.at(col.x1, 0.0).x).abs() < 1e-9, "{m:?}");
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, p1.x, p1.y));
    let [Action::Exec(id, p)] = a.as_slice() else { panic!("{a:?}") };
    assert_eq!(id, "text.thread");
    let r: Vec<f64> = p["rect"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert_eq!((r[0], r[2]), (col.x0, col.x1), "{p}");
}

#[test]
fn alt_click_stays_loaded() {
    let mut td = thread_doc();
    let original = td.d.clone();
    let mut t = create("selection");
    let alt = Mods { alt: true, ..Default::default() };
    let col = td.d.spreads[0].pages[0].column_rects()[0];
    let empty = td.at(200.0, 600.0);
    let new_frame_from =
        |f: ItemId| thread_exec(serde_json::json!({"from": f.0, "rect": [col.x0, 600.0, col.x1, col.y1], "spread": {"kind": "doc", "index": 0}}));
    {
        let cx = td.cx();
        click(&mut t, &cx, td.port(td.a, true), Mods::default());
        assert_eq!(click(&mut t, &cx, td.at(175.0, 450.0), alt), thread_exec(serde_json::json!({"from": td.a.0, "to": td.e.0})));
        assert_eq!(t.cursor(&cx, td.at(500.0, 700.0), Mods::default()), Cursor::LoadedText);
        // The thread failed (the document is unchanged): still loaded from a.
        assert_eq!(click(&mut t, &cx, empty, alt), new_frame_from(td.a));
    }
    // That click's command ran: the next click threads after the frame it added.
    let (n, _) =
        td.d.add_text_frame(SpreadRef::Doc(0), Rect::new(col.x0, 600.0, col.x1, col.y1), td.d.default_layer(), "", ParaFormat::default()).unwrap();
    td.d.thread(td.a, n).unwrap();
    {
        let cx = td.cx();
        assert_eq!(click(&mut t, &cx, td.at(175.0, 450.0), alt), thread_exec(serde_json::json!({"from": n.0, "to": td.e.0})));
    }
    // Undone: back on a, not on a's old neighbour or the frame the undo removed.
    td.d = original;
    {
        let cx = td.cx();
        assert_eq!(click(&mut t, &cx, empty, Mods::default()), new_frame_from(td.a));
    }
    // From x, which threads into y: when threading e in between fails, x stays loaded, not y.
    let td = ThreadDoc { s: Selection::items(vec![td.x]), ..td };
    let cx = td.cx();
    click(&mut t, &cx, td.port(td.x, true), Mods::default());
    assert_eq!(click(&mut t, &cx, td.at(175.0, 450.0), alt), thread_exec(serde_json::json!({"from": td.x.0, "to": td.e.0})));
    assert_eq!(click(&mut t, &cx, empty, Mods::default()), new_frame_from(td.x));
}

#[test]
fn escape_unloads_and_keeps_the_selection() {
    let td = thread_doc();
    let cx = td.cx();
    let mut t = create("selection");
    click(&mut t, &cx, td.port(td.a, true), Mods::default());
    assert_eq!(t.key(&cx, ToolKey::Escape, Mods::default()), vec![Action::Handled]);
    assert_eq!(t.cursor(&cx, td.at(500.0, 700.0), Mods::default()), Cursor::Arrow);
    // An ordinary click on empty space deselects again.
    let p = td.at(500.0, 700.0);
    assert_eq!(
        t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p.x, p.y)),
        vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": []}))]
    );
}

#[test]
fn loaded_click_on_the_linked_frame_unthreads() {
    // x is selected; its out port links to y.
    let td = thread_doc();
    let td = ThreadDoc { s: Selection::items(vec![td.x]), ..td };
    let cx = td.cx();
    let mut t = create("selection");
    click(&mut t, &cx, td.port(td.x, true), Mods::default());
    let over_y = td.at(375.0, 450.0);
    assert_eq!(t.cursor(&cx, over_y, Mods::default()), Cursor::Unthread);
    assert_eq!(
        click(&mut t, &cx, over_y, Mods::default()),
        vec![Action::Exec("text.unthread".into(), serde_json::json!({"frame": td.x.0, "side": "after"}))]
    );
    // From y's in port, x is the frame before.
    let td = ThreadDoc { s: Selection::items(vec![td.y]), ..td };
    let cx = td.cx();
    click(&mut t, &cx, td.port(td.y, false), Mods::default());
    assert_eq!(
        click(&mut t, &cx, td.at(375.0, 130.0), Mods::default()),
        vec![Action::Exec("text.unthread".into(), serde_json::json!({"frame": td.y.0, "side": "before"}))]
    );
}

#[test]
fn in_port_threads_in_front() {
    let td = thread_doc();
    let cx = td.cx();
    let mut t = create("selection");
    click(&mut t, &cx, td.port(td.a, false), Mods::default());
    assert_eq!(click(&mut t, &cx, td.at(175.0, 450.0), Mods::default()), thread_exec(serde_json::json!({"from": td.e.0, "to": td.a.0})));
}

#[test]
fn double_click_on_a_port_breaks_its_link() {
    let td = thread_doc();
    let td = ThreadDoc { s: Selection::items(vec![td.x]), ..td };
    let cx = td.cx();
    // A double click sent as such (control channel), and the canvas's second press.
    let second = |p: Point| [PointerEvent::new(PointerKind::DoubleClick, p.x, p.y), PointerEvent::new(PointerKind::Down, p.x, p.y).with_clicks(2)];
    let p = td.port(td.x, true);
    for ev in second(p) {
        let mut t = create("selection");
        click(&mut t, &cx, p, Mods::default());
        let a = t.pointer(&cx, &ev);
        assert_eq!(a, vec![Action::Exec("text.unthread".into(), serde_json::json!({"frame": td.x.0, "side": "after"}))], "{ev:?}");
        assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, p.x, p.y)).is_empty());
        assert_eq!(t.cursor(&cx, td.at(500.0, 700.0), Mods::default()), Cursor::Arrow);
        // The in port of the first frame has no link: nothing to break.
        let q = td.port(td.x, false);
        for ev in second(q) {
            assert!(t.pointer(&cx, &ev).is_empty(), "{ev:?}");
        }
    }
}

/// With the Type tool, a drag that starts in an empty rectangle draws a new text frame over it
/// (the rectangle stays as it is), as InDesign's does; a click still turns the rectangle into a
/// text frame with the caret in it.
#[test]
fn type_tool_drag_over_an_empty_frame_draws_a_new_text_frame() {
    let mut d = Document::new(&NewDocument::default());
    let id = add_rect(&mut d, Rect::new(100.0, 100.0, 300.0, 300.0));
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let at = |x: f64, y: f64| (x + off.x, y + off.y);
    let mut t = create("type");
    let (x, y) = at(120.0, 120.0);
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, x, y)).is_empty());
    let (x1, y1) = at(280.0, 200.0);
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, x1, y1));
    assert!(matches!(&a[..], [Action::Begin(_), Action::Preview(cmd, p)] if cmd == "frame.create" && p["content"] == "text"), "{a:?}");
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, x1, y1)), vec![Action::Commit]);
    // A click: the caret goes into the rectangle, which becomes a text frame.
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, x, y)).is_empty());
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, x, y));
    assert!(matches!(&a[..], [Action::Exec(cmd, p)] if cmd == "text.placeCaret" && p["frame"] == id.0), "{a:?}");
    // A release away from the press with no drag in between isn't a click: no caret, no conversion.
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, x, y)).is_empty());
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, x1, y1)).is_empty());
}

/// With the Type tool, a click (Shift or not) on empty page or on the pasteboard drops the caret
/// and the frame holding it, as InDesign's does; a drag from there still draws a new text frame.
#[test]
fn type_tool_click_on_empty_page_or_pasteboard_deselects() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (fid, story) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 300.0, 200.0), lid, "Words", ParaFormat::default()).unwrap();
    let caret = designcraft_doc::TextSel { story, anchor: 2, focus: 2, frame: Some(fid), cell: None };
    let (s, c, l) = (Selection::text(caret), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let at = |x: f64, y: f64| Point::new(x + off.x, y + off.y);
    let deselect = vec![Action::Exec("edit.deselectAll".into(), serde_json::json!({}))];
    let mut t = create("type");
    let (page, pasteboard) = (at(200.0, 500.0), at(-60.0, 300.0));
    assert!(cx.hit(page).is_none() && cx.hit(pasteboard).is_none());
    assert_eq!(click(&mut t, &cx, page, Mods::default()), deselect, "empty page");
    assert_eq!(click(&mut t, &cx, pasteboard, Mods::default()), deselect, "pasteboard");
    assert_eq!(click(&mut t, &cx, page, Mods { shift: true, ..Mods::default() }), deselect, "Shift-click");
    // A drag from empty page draws a new text frame and keeps the selection until it's made.
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, page.x, page.y)).is_empty());
    let end = at(280.0, 600.0);
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, end.x, end.y));
    assert!(matches!(&a[..], [Action::Begin(_), Action::Preview(cmd, _)] if cmd == "frame.create"), "{a:?}");
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, end.x, end.y)), vec![Action::Commit]);
    // A click in the frame still places the caret, and with nothing selected a click asks for nothing.
    let a = click(&mut t, &cx, at(150.0, 110.0), Mods::default());
    assert!(matches!(&a[0], Action::Exec(cmd, p) if cmd == "text.placeCaret" && p["frame"] == fid.0), "{a:?}");
    let none = Selection::default();
    assert!(click(&mut t, &ctx(&d, &none, &c, &l), page, Mods::default()).is_empty());
}

#[test]
fn type_tool_cursor_switches_to_crosshair_outside_text_frames() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (tf, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(50.0, 50.0, 150.0, 120.0), lid, "Hi", ParaFormat::default()).unwrap();
    let (locked_tf, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(200.0, 50.0, 300.0, 120.0), lid, "Locked", ParaFormat::default()).unwrap();
    d.item_mut(locked_tf).unwrap().locked = true;
    let empty_rect = add_rect(&mut d, Rect::new(50.0, 180.0, 150.0, 250.0));
    let locked_empty = add_rect(&mut d, Rect::new(200.0, 180.0, 300.0, 250.0));
    d.item_mut(locked_empty).unwrap().locked = true;
    let gfx = graphic_frame(&mut d); // at [100, 100, 200, 200]; place outside other boxes
    d.item_mut(gfx).unwrap().xf = designcraft_geom::Affine::translate(designcraft_geom::Vec2::new(260.0, 180.0));
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let at = |x: f64, y: f64| Point::new(x + off.x, y + off.y);
    let mut t = create("type");
    assert_eq!(t.cursor(&cx, at(450.0, 500.0), Mods::default()), Cursor::Crosshair, "empty page");
    assert_eq!(t.cursor(&cx, at(-40.0, 200.0), Mods::default()), Cursor::Crosshair, "pasteboard");
    assert_eq!(t.cursor(&cx, at(400.0, 320.0), Mods::default()), Cursor::Crosshair, "graphic frame");
    assert_eq!(t.cursor(&cx, at(250.0, 210.0), Mods::default()), Cursor::Crosshair, "locked empty frame");
    assert_eq!(t.cursor(&cx, at(100.0, 80.0), Mods::default()), Cursor::Text, "text frame ({tf:?})");
    assert_eq!(t.cursor(&cx, at(250.0, 80.0), Mods::default()), Cursor::Text, "locked text frame");
    assert_eq!(t.cursor(&cx, at(100.0, 210.0), Mods::default()), Cursor::Text, "convertible empty frame ({empty_rect:?})");
    // While actively drawing a new text frame, the crosshair stays even while dragging over text.
    let start = at(450.0, 500.0);
    let over_text = at(100.0, 80.0);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, start.x, start.y));
    t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, over_text.x, over_text.y));
    assert_eq!(t.cursor(&cx, over_text, Mods::default()), Cursor::Crosshair, "drawing keeps crosshair");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Up, over_text.x, over_text.y));
}

#[test]
fn type_tool_click_on_margin_or_column_top_left_creates_text_frame() {
    let rect_of = |actions: &[Action]| -> Option<Rect> {
        actions.iter().find_map(|a| match a {
            Action::Exec(cmd, p) if cmd == "frame.create" && p["content"] == "text" && p["caret"] == true => {
                let r = p["rect"].as_array()?;
                Some(Rect::new(r[0].as_f64()?, r[1].as_f64()?, r[2].as_f64()?, r[3].as_f64()?))
            }
            _ => None,
        })
    };
    // 1-column page: clicking within the snap zone of the margin's top-left corner fills the margins.
    let d1 = Document::new(&NewDocument::default());
    let m1 = d1.spreads[0].pages[0].margin_rect();
    let (s, c, l1) = (Selection::default(), Cache::new(), CanvasLayout::new(&d1, false));
    let mut cx1 = ctx(&d1, &s, &c, &l1);
    cx1.snap = SnapView::FACTORY;
    let off1 = l1.xf(SpreadRef::Doc(0)).translation();
    let at1 = |x: f64, y: f64| Point::new(x + off1.x, y + off1.y);
    let mut t = create("type");
    let got = rect_of(&click(&mut t, &cx1, at1(m1.x0 + 2.0, m1.y0 - 2.0), Mods::default())).expect("margin frame created");
    assert_eq!(got, m1);

    // Guides hidden or Snap to Guides off: clicking the corner does not auto-create a frame.
    let mut cx_off = ctx(&d1, &s, &c, &l1);
    cx_off.snap = SnapView { snap_to_guides: false, ..SnapView::FACTORY };
    assert!(click(&mut t, &cx_off, at1(m1.x0, m1.y0), Mods::default()).is_empty());
    cx_off.snap = SnapView { show_guides: false, ..SnapView::FACTORY };
    assert!(click(&mut t, &cx_off, at1(m1.x0, m1.y0), Mods::default()).is_empty());

    // Dragging from the margin corner draws a custom-sized frame and shows the size readout.
    let start = at1(m1.x0 + 1.0, m1.y0 + 1.0);
    let end = at1(m1.x0 + 160.0, m1.y0 + 90.0);
    assert!(t.pointer(&cx1, &PointerEvent::new(PointerKind::Down, start.x, start.y)).is_empty());
    let drag = t.pointer(&cx1, &PointerEvent::new(PointerKind::Drag, end.x, end.y));
    let preview_rect = drag
        .iter()
        .find_map(|a| match a {
            Action::Preview(cmd, p) if cmd == "frame.create" => p["rect"].as_array(),
            _ => None,
        })
        .expect("drag preview");
    assert!((preview_rect[0].as_f64().unwrap() - m1.x0).abs() < 1e-4, "start snapped to margin x0");
    assert!((preview_rect[1].as_f64().unwrap() - m1.y0).abs() < 1e-4, "start snapped to margin y0");
    assert!(preview_rect[2].as_f64().unwrap() < m1.x1 - 100.0, "drag keeps custom width");
    assert!(t.overlays(&cx1).iter().any(|o| matches!(o, Overlay::Measure { text, .. } if text.contains("W:") && text.contains("H:"))));
    assert_eq!(t.pointer(&cx1, &PointerEvent::new(PointerKind::Up, end.x, end.y)), vec![Action::Commit]);

    // Multi-column page: clicking the top-left of each column creates a frame of that column's size.
    let mut d2 = Document::new(&NewDocument { columns: 2, gutter: 18.0, ..NewDocument::default() });
    let cols = d2.spreads[0].pages[0].column_rects();
    assert_eq!(cols.len(), 2);
    let l2 = CanvasLayout::new(&d2, false);
    let off2 = l2.xf(SpreadRef::Doc(0)).translation();
    let at2 = |x: f64, y: f64| Point::new(x + off2.x, y + off2.y);
    let mut cx2 = ctx(&d2, &s, &c, &l2);
    cx2.snap = SnapView::FACTORY;
    assert_eq!(rect_of(&click(&mut t, &cx2, at2(cols[0].x0 + 1.5, cols[0].y0 + 1.5), Mods::default())), Some(cols[0]));
    assert_eq!(rect_of(&click(&mut t, &cx2, at2(cols[1].x0 - 1.5, cols[1].y0 + 1.5), Mods::default())), Some(cols[1]));

    // An existing text frame already sitting at the margin corner receives the caret instead.
    let lid = d2.default_layer();
    let (existing, _) = d2.add_text_frame(SpreadRef::Doc(0), cols[0], lid, "", ParaFormat::default()).unwrap();
    let mut cx_existing = ctx(&d2, &s, &c, &l2);
    cx_existing.snap = SnapView::FACTORY;
    let a = click(&mut t, &cx_existing, at2(cols[0].x0, cols[0].y0), Mods::default());
    assert!(matches!(a.first(), Some(Action::Exec(cmd, p)) if cmd == "text.placeCaret" && p["frame"] == existing.0), "{a:?}");
    assert!(rect_of(&a).is_none(), "must not create a duplicate frame over an existing text frame");

    // A graphic frame or group covering a column corner must not trigger corner click-to-create.
    let gfx = graphic_frame(&mut d2);
    d2.item_mut(gfx).unwrap().path = shapes::rectangle(cols[1]);
    let mut cx_gfx = ctx(&d2, &s, &c, &l2);
    cx_gfx.snap = SnapView::FACTORY;
    assert!(click(&mut t, &cx_gfx, at2(cols[1].x0, cols[1].y0), Mods::default()).is_empty(), "graphic frame blocks corner click");

    let mut d_group = Document::new(&NewDocument::default());
    let gm = d_group.spreads[0].pages[0].margin_rect();
    let glid = d_group.default_layer();
    let child = Item::new(ItemId(d_group.alloc()), glid, Shape::Rectangle, shapes::rectangle(gm));
    let mut group = Item::new(ItemId(d_group.alloc()), glid, Shape::Group, shapes::rectangle(gm));
    group.content = designcraft_doc::item::Content::Group { items: vec![Arc::new(child)] };
    d_group.insert_item(SpreadRef::Doc(0), group, None).unwrap();
    let lg = CanvasLayout::new(&d_group, false);
    let off_g = lg.xf(SpreadRef::Doc(0)).translation();
    let mut cx_g = ctx(&d_group, &s, &c, &lg);
    cx_g.snap = SnapView::FACTORY;
    assert!(click(&mut t, &cx_g, Point::new(gm.x0 + off_g.x, gm.y0 + off_g.y), Mods::default()).is_empty(), "group blocks corner click");

    // Pressing Escape while a corner click (or empty-frame convert press) is pending cancels it.
    let corner_pt = at1(m1.x0, m1.y0);
    assert!(t.pointer(&cx1, &PointerEvent::new(PointerKind::Down, corner_pt.x, corner_pt.y)).is_empty());
    assert_eq!(t.key(&cx1, ToolKey::Escape, Mods::default()), vec![Action::Handled]);
    assert!(t.pointer(&cx1, &PointerEvent::new(PointerKind::Up, corner_pt.x, corner_pt.y)).is_empty());

    let mut d_conv = Document::new(&NewDocument::default());
    let _empty = add_rect(&mut d_conv, Rect::new(100.0, 100.0, 200.0, 200.0));
    let lc = CanvasLayout::new(&d_conv, false);
    let off_c = lc.xf(SpreadRef::Doc(0)).translation();
    let cx_c = ctx(&d_conv, &s, &c, &lc);
    let conv_pt = Point::new(150.0 + off_c.x, 150.0 + off_c.y);
    assert!(t.pointer(&cx_c, &PointerEvent::new(PointerKind::Down, conv_pt.x, conv_pt.y)).is_empty());
    assert_eq!(t.key(&cx_c, ToolKey::Escape, Mods::default()), vec![Action::Handled]);
    assert!(t.pointer(&cx_c, &PointerEvent::new(PointerKind::Up, conv_pt.x, conv_pt.y)).is_empty());
}

#[test]
fn type_tool_drag_snaps_to_guides_without_snapping_to_its_own_preview() {
    let mut d = Document::new(&NewDocument::default());
    d.settings.baseline_grid.increment = 0.0;
    let guide = |orientation, position| Guide { orientation, position, spread: true, locked: false, layer: None, liquid: false };
    {
        let guides = &mut Arc::make_mut(&mut d.spreads[0]).pages[0].guides;
        guides.push(guide(Orientation::Vertical, 120.0));
        guides.push(guide(Orientation::Horizontal, 140.0));
        guides.push(guide(Orientation::Vertical, 340.0));
        guides.push(guide(Orientation::Horizontal, 280.0));
    }
    let snap = SnapView { snap_to_document_grid: false, ..SnapView::FACTORY };
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let mut cx = ctx(&d, &s, &c, &l);
    cx.snap = snap;
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let at = |x: f64, y: f64| Point::new(x + off.x, y + off.y);
    let rect_of = |actions: &[Action]| -> Rect {
        let r = actions
            .iter()
            .find_map(|a| match a {
                Action::Preview(cmd, p) if cmd == "frame.create" => p["rect"].as_array(),
                _ => None,
            })
            .expect("frame.create preview");
        Rect::new(r[0].as_f64().unwrap(), r[1].as_f64().unwrap(), r[2].as_f64().unwrap(), r[3].as_f64().unwrap())
    };
    let mut t = create("type");
    let down = at(122.0, 138.0);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, down.x, down.y));
    let first = rect_of(&t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, at(220.0, 210.0).x, at(220.0, 210.0).y)));
    assert!((first.x0 - 120.0).abs() < 1e-4 && (first.y0 - 140.0).abs() < 1e-4, "start snapped to guides: {first:?}");

    // Simulate the engine having applied the preview text frame into `doc` and placed the caret in it.
    let lid = d.default_layer();
    let (preview_id, preview_story) = d.add_text_frame(SpreadRef::Doc(0), first, lid, "", ParaFormat::default()).unwrap();
    let preview_sel = Selection::text(designcraft_doc::TextSel { story: preview_story, anchor: 0, focus: 0, frame: Some(preview_id), cell: None });
    let mut cx2 = ctx(&d, &preview_sel, &c, &l);
    cx2.snap = snap;
    // Moving by 2 pt (< 4 pt snap zone) must advance instead of sticking to the preview frame's own edge.
    let step = rect_of(&t.pointer(&cx2, &PointerEvent::new(PointerKind::Drag, at(222.0, 212.0).x, at(222.0, 212.0).y)));
    assert!((step.x1 - 222.0).abs() < 1e-4 && (step.y1 - 212.0).abs() < 1e-4, "must not self-snap: {step:?}");
    // Reaching the far guides snaps both moving edges to them while keeping the locked start anchor.
    let final_r = rect_of(&t.pointer(&cx2, &PointerEvent::new(PointerKind::Drag, at(338.0, 282.0).x, at(338.0, 282.0).y)));
    assert!((final_r.x0 - 120.0).abs() < 1e-4 && (final_r.y0 - 140.0).abs() < 1e-4, "anchor kept: {final_r:?}");
    assert!((final_r.x1 - 340.0).abs() < 1e-4 && (final_r.y1 - 280.0).abs() < 1e-4, "end snapped to guides: {final_r:?}");
    assert_eq!(t.pointer(&cx2, &PointerEvent::new(PointerKind::Up, at(338.0, 282.0).x, at(338.0, 282.0).y)), vec![Action::Commit]);
}

#[test]
fn type_tool_vertical_drag_readout_matches_minimum_frame_width() {
    let mut d = Document::new(&NewDocument::default());
    d.settings.horizontal_units = Unit::Points;
    d.settings.vertical_units = Unit::Points;
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let mut cx = ctx(&d, &s, &c, &l);
    cx.snap = SnapView::OFF;
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let mut t = create("type");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 120.0 + off.x, 120.0 + off.y));
    let actions = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 120.0 + off.x, 220.0 + off.y));
    let rect = actions
        .iter()
        .find_map(|a| match a {
            Action::Preview(cmd, p) if cmd == "frame.create" => p["rect"].as_array(),
            _ => None,
        })
        .expect("frame.create preview");
    let width = rect[2].as_f64().unwrap() - rect[0].as_f64().unwrap();
    assert!(width >= 0.5, "preview width clamped to frame.create minimum: {width}");
    let measure = t
        .overlays(&cx)
        .into_iter()
        .find_map(|o| match o {
            Overlay::Measure { text, .. } => Some(text),
            _ => None,
        })
        .expect("measure overlay");
    assert!(measure.contains("W: 0.5 pt"), "readout should match minimum width, got: {measure}");
}

#[test]
fn refused_preview_does_not_exclude_pre_existing_selection_from_snapping() {
    let mut d = Document::new(&NewDocument::default());
    d.settings.baseline_grid.increment = 0.0;
    let lid = d.default_layer();
    let (existing_id, existing_story) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(300.0, 100.0, 400.0, 240.0), lid, "Old", ParaFormat::default()).unwrap();
    let snap = SnapView { snap_to_guides: false, snap_to_document_grid: false, ..SnapView::FACTORY };
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let at = |x: f64, y: f64| Point::new(x + off.x, y + off.y);
    let rect_of = |actions: &[Action]| -> Rect {
        let r = actions
            .iter()
            .find_map(|a| match a {
                Action::Preview(cmd, p) if cmd == "frame.create" => p["rect"].as_array(),
                _ => None,
            })
            .expect("frame.create preview");
        Rect::new(r[0].as_f64().unwrap(), r[1].as_f64().unwrap(), r[2].as_f64().unwrap(), r[3].as_f64().unwrap())
    };

    // TypeTool: caret remains in `existing_id` (simulating a refused Begin / dropped Preview).
    let text_sel = Selection::text(designcraft_doc::TextSel { story: existing_story, anchor: 0, focus: 0, frame: Some(existing_id), cell: None });
    let mut cx_text = ctx(&d, &text_sel, &c, &l);
    cx_text.snap = snap;
    let mut type_tool = create("type");
    type_tool.pointer(&cx_text, &PointerEvent::new(PointerKind::Down, at(120.0, 120.0).x, at(120.0, 120.0).y));
    let _ = type_tool.pointer(&cx_text, &PointerEvent::new(PointerKind::Drag, at(220.0, 180.0).x, at(220.0, 180.0).y));
    let r = rect_of(&type_tool.pointer(&cx_text, &PointerEvent::new(PointerKind::Drag, at(298.0, 200.0).x, at(298.0, 200.0).y)));
    assert!((r.x1 - 300.0).abs() < 1e-4, "TypeTool must still snap to unchanged pre-drag frame: {r:?}");

    // FrameTool: item selection remains `[existing_id]` (simulating a refused Begin / dropped Preview).
    let item_sel = Selection::items(vec![existing_id]);
    let mut cx_item = ctx(&d, &item_sel, &c, &l);
    cx_item.snap = snap;
    let mut frame_tool = create("rectangleFrame");
    frame_tool.pointer(&cx_item, &PointerEvent::new(PointerKind::Down, at(120.0, 120.0).x, at(120.0, 120.0).y));
    let _ = frame_tool.pointer(&cx_item, &PointerEvent::new(PointerKind::Drag, at(220.0, 180.0).x, at(220.0, 180.0).y));
    let r = rect_of(&frame_tool.pointer(&cx_item, &PointerEvent::new(PointerKind::Drag, at(298.0, 200.0).x, at(298.0, 200.0).y)));
    assert!((r.x1 - 300.0).abs() < 1e-4, "FrameTool must still snap to unchanged pre-drag selection: {r:?}");
}

#[test]
fn type_tool_escape_cancels_active_frame_draw() {
    let mut d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let at = |x: f64, y: f64| Point::new(x + off.x, y + off.y);

    let mut t = create("type");
    let p0 = at(120.0, 120.0);
    let p1 = at(240.0, 200.0);
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p0.x, p0.y)).is_empty());
    let drag = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p1.x, p1.y));
    assert!(matches!(drag.first(), Some(Action::Begin(label)) if label == "Create Text Frame"), "{drag:?}");
    assert!(matches!(drag.get(1), Some(Action::Preview(cmd, _)) if cmd == "frame.create"), "{drag:?}");
    assert!(t.busy());
    assert!(!t.overlays(&cx).is_empty());

    // Simulate the preview text frame now holding the caret, which previously caused Escape to
    // fall through to `SwitchTool("selection")` + `text.exitToFrame` and leave the interaction open.
    let lid = d.default_layer();
    let (preview_id, preview_story) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(120.0, 120.0, 240.0, 200.0), lid, "", ParaFormat::default()).unwrap();
    let preview_sel = Selection::text(designcraft_doc::TextSel { story: preview_story, anchor: 0, focus: 0, frame: Some(preview_id), cell: None });
    let l2 = CanvasLayout::new(&d, false);
    let cx_preview = ctx(&d, &preview_sel, &c, &l2);

    assert_eq!(t.key(&cx_preview, ToolKey::Escape, Mods::default()), vec![Action::Cancel]);
    assert!(!t.busy());
    assert!(t.overlays(&cx_preview).is_empty());
    let p2 = at(280.0, 240.0);
    assert!(t.pointer(&cx_preview, &PointerEvent::new(PointerKind::Drag, p2.x, p2.y)).is_empty());
    assert!(t.pointer(&cx_preview, &PointerEvent::new(PointerKind::Up, p2.x, p2.y)).is_empty());
}

#[test]
fn clicks_in_a_row_edit_and_select_text() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (fid, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 300.0, 200.0), lid, "Two words", ParaFormat::default()).unwrap();
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let (x, y) = (150.0 + off.x, 110.0 + off.y);
    let press = |n: u8| PointerEvent::new(PointerKind::Down, x, y).with_clicks(n);
    // Selection tool: the second press of a double click edits the text there.
    let mut t = create("selection");
    let a = t.pointer(&cx, &press(1));
    assert!(matches!(&a[0], Action::Exec(id, _) if id == "selection.set"), "{a:?}");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Up, x, y));
    let a = t.pointer(&cx, &press(2));
    assert_eq!(a.first(), Some(&Action::SwitchTool("type".into())));
    assert!(matches!(&a[1], Action::Exec(id, p) if id == "text.placeCaret" && p["frame"] == fid.0), "{a:?}");
    // Type tool: word, line, paragraph, then the story.
    let mut t = create("type");
    let unit = |a: Vec<Action>| match a.as_slice() {
        [Action::Exec(id, p)] if id == "text.selectAt" => p["unit"].as_str().map(str::to_string),
        [Action::Exec(id, _)] if id == "text.placeCaret" => None,
        other => panic!("{other:?}"),
    };
    assert_eq!(unit(t.pointer(&cx, &press(1))), None);
    for (n, want) in [(2, "word"), (3, "line"), (4, "paragraph"), (5, "story"), (9, "story")] {
        assert_eq!(unit(t.pointer(&cx, &press(n))).as_deref(), Some(want), "{n} clicks");
    }
    // A double click sent as such (control channel) selects a word too.
    assert_eq!(unit(t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, x, y))).as_deref(), Some("word"));
    // Moving while pressed extends the selection by the unit the clicks chose (#981).
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, x + 40.0, y));
    assert!(matches!(&a[..], [Action::Exec(id, p)] if id == "text.extendTo" && p["unit"] == "word" && p["frame"] == fid.0), "{a:?}");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Up, x + 40.0, y));
    t.pointer(&cx, &press(3));
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, x + 40.0, y));
    assert!(matches!(&a[..], [Action::Exec(id, p)] if id == "text.extendTo" && p["unit"] == "line"), "{a:?}");
    // One click, then a drag: a character at a time, as before.
    t.pointer(&cx, &PointerEvent::new(PointerKind::Up, x + 40.0, y));
    t.pointer(&cx, &press(1));
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, x + 40.0, y));
    assert!(matches!(&a[..], [Action::Exec(id, p)] if id == "text.extendTo" && p.get("unit").is_none()), "{a:?}");
}

/// A 100×100 frame at (100, 100) holding a 200×100 graphic that overhangs it.
fn graphic_frame(doc: &mut Document) -> ItemId {
    let id = ItemId(doc.alloc());
    let mut item = Item::new(id, doc.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(100.0, 100.0, 200.0, 200.0)));
    item.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: designcraft_doc::AssetId(1),
        size: (200.0, 100.0),
        xf: designcraft_geom::Affine::translate((50.0, 100.0)),
        clip: None,
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    });
    doc.insert_item(SpreadRef::Doc(0), item, None).unwrap();
    id
}

fn preview_params(a: &[Action]) -> serde_json::Value {
    match a.last() {
        Some(Action::Preview(cmd, p)) if cmd == "transform.move" => p.clone(),
        other => panic!("{other:?}"),
    }
}

/// With text selected, the Eyedropper on a text frame picks up its text formatting instead of
/// copying the frame's fill and stroke onto the selection (InDesign's Eyedropper).
#[test]
fn eyedropper_with_text_selected_picks_up_text_formatting() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (head, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 300.0, 140.0), lid, "Header", ParaFormat::default()).unwrap();
    let (_, body) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 200.0, 300.0, 300.0), lid, "Body", ParaFormat::default()).unwrap();
    let s = Selection::text(designcraft_doc::TextSel { story: body, anchor: 0, focus: 4, frame: None, cell: None });
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("eyedropper");
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 150.0 + off.x, 120.0 + off.y));
    assert_eq!(a, vec![Action::Exec("type.pickUpFormat".into(), serde_json::json!({"frame": head.0, "point": [150.0, 120.0]}))]);
}

/// With text selected, clicking a filled shape inside a group takes the colour from that shape:
/// the group itself has no fill, so naming it failed with "no fill colour".
#[test]
fn eyedropper_with_text_selected_reads_the_filled_shape_inside_a_group() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, body) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 200.0, 300.0, 300.0), lid, "Body", ParaFormat::default()).unwrap();
    let rect = Rect::new(400.0, 100.0, 500.0, 200.0);
    let inner = ItemId(d.alloc());
    let mut child = Item::new(inner, lid, Shape::Rectangle, shapes::rectangle(rect));
    child.fill.swatch = "[Black]".into();
    let gid = ItemId(d.alloc());
    let mut group = Item::new(gid, lid, Shape::Group, shapes::rectangle(rect));
    group.content = designcraft_doc::item::Content::Group { items: vec![Arc::new(child)] };
    d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
    let s = Selection::text(designcraft_doc::TextSel { story: body, anchor: 0, focus: 4, frame: None, cell: None });
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let cx = ctx(&d, &s, &c, &l);
    assert_eq!(cx.hit(Point::new(450.0 + off.x, 150.0 + off.y)).map(|(_, i)| i), Some(gid));
    let a = create("eyedropper").pointer(&cx, &PointerEvent::new(PointerKind::Down, 450.0 + off.x, 150.0 + off.y));
    assert_eq!(a, vec![Action::Exec("object.matchAttributes".into(), serde_json::json!({"from": inner.0}))]);
}

/// With text selected, clicking a text frame inside a group picks up its text formatting, not a
/// colour from the frame or a shape behind it.
#[test]
fn eyedropper_with_text_selected_picks_up_formatting_of_a_text_frame_in_a_group() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, body) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 200.0, 300.0, 300.0), lid, "Body", ParaFormat::default()).unwrap();
    let (head, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(400.0, 100.0, 500.0, 200.0), lid, "Header", ParaFormat::default()).unwrap();
    let rect = Rect::new(400.0, 100.0, 500.0, 200.0);
    let back = ItemId(d.alloc());
    let mut shape = Item::new(back, lid, Shape::Rectangle, shapes::rectangle(rect));
    shape.fill.swatch = "[Black]".into();
    let frame = d.item(head).unwrap().clone();
    let gid = ItemId(d.alloc());
    let mut group = Item::new(gid, lid, Shape::Group, shapes::rectangle(rect));
    group.content = designcraft_doc::item::Content::Group { items: vec![Arc::new(shape), Arc::new(frame)] };
    d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
    let s = Selection::text(designcraft_doc::TextSel { story: body, anchor: 0, focus: 4, frame: None, cell: None });
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let cx = ctx(&d, &s, &c, &l);
    let a = create("eyedropper").pointer(&cx, &PointerEvent::new(PointerKind::Down, 450.0 + off.x, 150.0 + off.y));
    assert_eq!(a, vec![Action::Exec("type.pickUpFormat".into(), serde_json::json!({"frame": head.0, "point": [450.0, 150.0]}))]);
}

#[test]
fn direct_selection_drags_content_inside_its_frame() {
    let mut d = Document::new(&NewDocument::default());
    let f = graphic_frame(&mut d);
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let none = Selection::default();
    let mut t = create("directSelection");
    let at = spread_pt(&l, 120.0, 130.0);
    let a = t.pointer(&ctx(&d, &none, &c, &l), &PointerEvent::new(PointerKind::Down, at.x, at.y));
    assert_eq!(a, vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [f.0], "content": true}))]);
    let sel = Selection { content: true, ..Selection::items(vec![f]) };
    let cx = ctx(&d, &sel, &c, &l);
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, at.x + 15.0, at.y - 4.0));
    assert_eq!(a.first(), Some(&Action::Begin("Move Content".into())));
    let p = preview_params(&a);
    assert_eq!(
        (p["dx"].as_f64(), p["dy"].as_f64(), &p["content"], &p["ids"]),
        (Some(15.0), Some(-4.0), &serde_json::json!(true), &serde_json::json!([f.0]))
    );
    assert_eq!(t.cursor(&cx, at, Mods::default()), Cursor::HandGrab);
    assert!(t.overlays(&cx).contains(&Overlay::ContentGhost(f)));
    // Shift keeps the drag on one axis.
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, at.x + 15.0, at.y - 4.0).with_mods(Mods { shift: true, ..Default::default() }));
    let p = preview_params(&a);
    assert_eq!((p["dx"].as_f64(), p["dy"].as_f64()), (Some(15.0), Some(0.0)));
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, at.x + 15.0, at.y)), vec![Action::Commit]);
}

#[test]
fn selection_tool_moves_selected_content_and_the_frame_otherwise() {
    let mut d = Document::new(&NewDocument::default());
    let f = graphic_frame(&mut d);
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let frame = Selection::items(vec![f]);
    let content = Selection { content: true, ..Selection::items(vec![f]) };
    let centre = spread_pt(&l, 150.0, 150.0);
    let mut t = create("selection");
    // Hovering the grabber shows the hand; it is there on hover before any click, too.
    assert_eq!(t.cursor(&ctx(&d, &Selection::default(), &c, &l), centre, Mods::default()), Cursor::Hand);
    let g = select::grabbers(&ctx(&d, &Selection::default(), &c, &l), Some(centre));
    assert!(matches!(g.as_slice(), [(id, p)] if *id == f && near(*p, centre)), "{g:?}");
    // Press on the grabber: the content is selected; the drag moves it.
    let a = t.pointer(&ctx(&d, &frame, &c, &l), &PointerEvent::new(PointerKind::Down, centre.x, centre.y));
    assert_eq!(a, vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [f.0], "content": true}))]);
    let a = t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Drag, centre.x - 20.0, centre.y + 10.0));
    let p = preview_params(&a);
    assert_eq!((p["dx"].as_f64(), p["dy"].as_f64(), &p["content"]), (Some(-20.0), Some(10.0), &serde_json::json!(true)));
    assert_eq!(t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Up, centre.x - 20.0, centre.y + 10.0)), vec![Action::Commit]);
    // With the content selected (the grabber, or a double-click), the pointer is a hand over it and
    // a drag anywhere on it moves it, as in InDesign (Dansky's Exclude Overlap tutorial, 7:13).
    let edge = spread_pt(&l, 115.0, 185.0);
    assert_eq!(t.cursor(&ctx(&d, &content, &c, &l), edge, Mods::default()), Cursor::Hand);
    assert!(t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Down, edge.x, edge.y)).is_empty());
    let a = t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Drag, edge.x + 30.0, edge.y));
    assert_eq!(a[0], Action::Begin("Move Content".into()));
    let p = preview_params(&a);
    assert_eq!((p["dx"].as_f64(), &p["content"]), (Some(30.0), &serde_json::json!(true)));
    t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Up, edge.x + 30.0, edge.y));
    // Shift keeps it on one axis; the content stays selected.
    let shift = Mods { shift: true, ..Default::default() };
    t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Down, edge.x, edge.y).with_mods(shift));
    let a = t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Drag, edge.x + 30.0, edge.y + 4.0).with_mods(shift));
    let p = preview_params(&a);
    assert_eq!((p["dx"].as_f64(), p["dy"].as_f64(), &p["content"]), (Some(30.0), Some(0.0), &serde_json::json!(true)));
    assert_eq!(
        t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Up, edge.x + 30.0, edge.y).with_mods(shift)),
        vec![Action::Commit]
    );
    // Off the content (the graphic overhangs the frame's sides only), a press selects as before.
    assert_eq!(t.cursor(&ctx(&d, &content, &c, &l), spread_pt(&l, 150.0, 250.0), Mods::default()), Cursor::Arrow);
    // With the frame selected, a drag away from the grabber moves the frame.
    t.pointer(&ctx(&d, &frame, &c, &l), &PointerEvent::new(PointerKind::Down, edge.x, edge.y));
    let a = t.pointer(&ctx(&d, &frame, &c, &l), &PointerEvent::new(PointerKind::Drag, edge.x, edge.y + 30.0));
    assert_eq!(a[0], Action::Begin("Move".into()));
    assert_eq!(preview_params(&a).get("content"), None);
}

#[test]
fn double_click_toggles_frame_and_content() {
    let mut d = Document::new(&NewDocument::default());
    let f = graphic_frame(&mut d);
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let at = spread_pt(&l, 120.0, 180.0);
    let mut t = create("selection");
    let frame = Selection::items(vec![f]);
    let content = Selection { content: true, ..Selection::items(vec![f]) };
    let set = |content: bool| vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [f.0], "content": content}))];
    // The canvas's presses in a row: the first selects the frame, the second its content.
    let a = t.pointer(&ctx(&d, &Selection::default(), &c, &l), &PointerEvent::new(PointerKind::Down, at.x, at.y));
    assert_eq!(a, vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [f.0], "content": false}))]);
    t.pointer(&ctx(&d, &frame, &c, &l), &PointerEvent::new(PointerKind::Up, at.x, at.y));
    assert_eq!(t.pointer(&ctx(&d, &frame, &c, &l), &PointerEvent::new(PointerKind::Down, at.x, at.y).with_clicks(2)), set(true));
    assert!(t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Up, at.x, at.y)).is_empty());
    // With the content selected, the first press keeps it and the second selects the frame.
    assert!(t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Down, at.x, at.y)).is_empty());
    t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Up, at.x, at.y));
    assert_eq!(t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Down, at.x, at.y).with_clicks(2)), set(false));
    // A double click sent as such (control channel) toggles too.
    let dbl = PointerEvent::new(PointerKind::DoubleClick, at.x, at.y);
    assert_eq!(t.pointer(&ctx(&d, &frame, &c, &l), &dbl), set(true));
    assert_eq!(t.pointer(&ctx(&d, &content, &c, &l), &dbl), set(false));
}

/// A 200 × 150 pt rectangle frame, selected.
fn live_corner_doc() -> (Document, ItemId) {
    let mut d = Document::new(&NewDocument::default());
    let id = add_rect(&mut d, Rect::new(100.0, 100.0, 300.0, 250.0));
    (d, id)
}

fn corner_preview(a: &[Action]) -> Vec<(String, f64)> {
    let p = match a {
        [Action::Preview(cmd, p)] | [Action::Exec(cmd, p)] if cmd == "object.cornerOptions" => p,
        other => panic!("{other:?}"),
    };
    p["corners"].as_array().unwrap().iter().map(|c| (c["shape"].as_str().unwrap().to_string(), c["size"].as_f64().unwrap())).collect()
}

fn diamonds(o: &[Overlay]) -> Vec<Point> {
    o.iter().filter_map(|o| if let Overlay::LiveCornerDiamond(p) = o { Some(*p) } else { None }).collect()
}

#[test]
fn live_corners_click_widget_then_drag_rounds_all_corners() {
    let (d, id) = live_corner_doc();
    let s = Selection { items: vec![id], ..Default::default() };
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let at = |x, y| spread_pt(&l, x, y);
    let mut t = create("selection");
    // The widget sits on the right edge, a little below the top-right corner.
    let w = at(300.0, 111.5);
    assert!(t.overlays(&cx).iter().any(|o| matches!(o, Overlay::LiveCornerWidget(p) if near(*p, w))));
    assert!(diamonds(&t.overlays(&cx)).is_empty());
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, w.x, w.y)), vec![Action::Handled]);
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, w.x, w.y)).is_empty());
    // Without corner sizes the diamonds sit 12 px along the top and bottom edges.
    let want = [at(112.0, 100.0), at(288.0, 100.0), at(288.0, 250.0), at(112.0, 250.0)];
    let got = diamonds(&t.overlays(&cx));
    assert!(got.len() == 4 && got.iter().zip(want).all(|(g, w)| near(*g, w)), "{got:?}");
    assert!(!t.overlays(&cx).iter().any(|o| matches!(o, Overlay::LiveCornerWidget(_))));
    // Drag the top-left diamond 20 pt toward the centre.
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, want[0].x, want[0].y));
    assert_eq!(a, vec![Action::Begin("Corner Options".into())]);
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, want[0].x + 20.0, want[0].y + 3.0));
    assert_eq!(corner_preview(&a), vec![("rounded".to_string(), 20.0); 4]);
    // The size stops at half the shorter side.
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, want[0].x + 500.0, want[0].y));
    assert_eq!(corner_preview(&a), vec![("rounded".to_string(), 75.0); 4]);
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, want[0].x + 500.0, want[0].y)), vec![Action::Commit]);
}

#[test]
fn live_corners_shift_drag_and_alt_click_change_one_corner() {
    let (mut d, id) = live_corner_doc();
    d.item_mut(id).unwrap().corners = designcraft_geom::corners::CornerOptions::uniform(designcraft_geom::corners::CornerShape::Rounded, 30.0);
    let s = Selection { items: vec![id], ..Default::default() };
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let at = |x, y| spread_pt(&l, x, y);
    let mut t = create("selection");
    let w = at(300.0, 111.5);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, w.x, w.y));
    t.pointer(&cx, &PointerEvent::new(PointerKind::Up, w.x, w.y));
    // With 30 pt corners the diamonds sit 30 pt along the edges.
    let tr = at(270.0, 100.0);
    assert!(diamonds(&t.overlays(&cx)).iter().any(|p| near(*p, tr)));
    let shift = Mods { shift: true, ..Default::default() };
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, tr.x, tr.y).with_mods(shift));
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, tr.x - 10.0, tr.y).with_mods(shift));
    let r = |n: f64| ("rounded".to_string(), n);
    assert_eq!(corner_preview(&a), vec![r(30.0), r(40.0), r(30.0), r(30.0)]);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Up, tr.x - 10.0, tr.y));
    // Alt-click steps the bottom-right corner's shape; Shift+Alt steps every corner.
    let br = at(270.0, 250.0);
    let alt = Mods { alt: true, ..Default::default() };
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, br.x, br.y).with_mods(alt));
    assert_eq!(corner_preview(&a), vec![r(30.0), r(30.0), ("inverseRounded".to_string(), 30.0), r(30.0)]);
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, br.x - 30.0, br.y).with_mods(alt)).is_empty());
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, br.x - 30.0, br.y)).is_empty());
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, br.x, br.y).with_mods(Mods { alt: true, shift: true, ..Default::default() }));
    assert_eq!(corner_preview(&a), vec![("inverseRounded".to_string(), 30.0); 4]);
}

#[test]
fn live_corners_end_on_escape_empty_click_and_other_selection() {
    let (mut d, id) = live_corner_doc();
    let other = add_rect(&mut d, Rect::new(400.0, 100.0, 500.0, 200.0));
    let s = Selection { items: vec![id], ..Default::default() };
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let w = spread_pt(&l, 300.0, 111.5);
    let mut t = create("selection");
    let enter = |t: &mut Box<dyn Tool>| {
        t.pointer(&cx, &PointerEvent::new(PointerKind::Down, w.x, w.y));
        t.pointer(&cx, &PointerEvent::new(PointerKind::Up, w.x, w.y));
        assert_eq!(diamonds(&t.overlays(&cx)).len(), 4);
    };
    // Escape leaves corner editing and keeps the selection; the next Escape deselects.
    enter(&mut t);
    assert_eq!(t.key(&cx, ToolKey::Escape, Mods::default()), vec![Action::Handled]);
    assert!(diamonds(&t.overlays(&cx)).is_empty());
    assert_eq!(t.key(&cx, ToolKey::Escape, Mods::default()), vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": []}))]);
    // A click on empty canvas.
    enter(&mut t);
    let e = spread_pt(&l, 350.0, 400.0);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, e.x, e.y));
    t.pointer(&cx, &PointerEvent::new(PointerKind::Up, e.x, e.y));
    assert!(diamonds(&t.overlays(&cx)).is_empty());
    // Another selection.
    enter(&mut t);
    let s2 = Selection { items: vec![other], ..Default::default() };
    let cx2 = ctx(&d, &s2, &c, &l);
    assert!(diamonds(&t.overlays(&cx2)).is_empty());
    t.pointer(&cx2, &PointerEvent::new(PointerKind::Move, 0.0, 0.0));
    assert!(diamonds(&t.overlays(&cx)).is_empty());
    // A frame too small on screen has no widget.
    let mut far = ctx(&d, &s, &c, &l);
    far.zoom = 0.1;
    assert!(!t.overlays(&far).iter().any(|o| matches!(o, Overlay::LiveCornerWidget(_))));
}

#[test]
fn live_corner_diamonds_follow_a_rotated_frame() {
    let mut d = Document::new(&NewDocument::default());
    let id = add_rotated(&mut d, Rect::new(100.0, 100.0, 300.0, 250.0), 30.0);
    let s = Selection { items: vec![id], ..Default::default() };
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let m = l.xf(SpreadRef::Doc(0)) * d.item(id).unwrap().xf;
    let mut t = create("selection");
    // The widget: 11.5 pt from the top-right corner along the turned right edge.
    let w = m * Point::new(300.0, 111.5);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, w.x, w.y));
    t.pointer(&cx, &PointerEvent::new(PointerKind::Up, w.x, w.y));
    let tl = m * Point::new(112.0, 100.0);
    assert!(diamonds(&t.overlays(&cx)).iter().any(|p| near(*p, tl)), "{:?}", t.overlays(&cx));
    // Dragging along the turned top edge sets the size.
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, tl.x, tl.y));
    let to = m * Point::new(137.0, 100.0);
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, to.x, to.y));
    let got = corner_preview(&a);
    assert!(got.iter().all(|(shape, size)| shape == "rounded" && (size - 25.0).abs() < 1e-6), "{got:?}");
}

#[test]
fn pen_cursor_shows_add_delete_and_close() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (fid, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 200.0, 200.0), lid, "", ParaFormat::default()).unwrap();
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let selected = Selection::items(vec![fid]);
    let none = Selection::default();
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let at = |x: f64, y: f64| Point::new(x + off.x, y + off.y);
    let mut t = create("pen");
    let m = Mods::default();

    let cx = ctx(&d, &selected, &c, &l);
    assert_eq!(t.cursor(&cx, at(200.0, 100.0), m), Cursor::PenDelete, "on a selected path's anchor");
    assert_eq!(t.cursor(&cx, at(150.0, 101.0), m), Cursor::PenAdd, "on a selected path's outline");
    assert_eq!(t.cursor(&cx, at(150.0, 150.0), m), Cursor::Pen, "inside, away from the outline");
    let click = |t: &mut Box<dyn Tool>, cx: &ToolContext, p: Point| {
        let down = t.pointer(cx, &PointerEvent::new(PointerKind::Down, p.x, p.y));
        let up = t.pointer(cx, &PointerEvent::new(PointerKind::Up, p.x, p.y));
        (down, up)
    };
    let (down, up) = click(&mut t, &cx, at(200.0, 100.0));
    assert_eq!(down, vec![Action::Exec("path.deleteAnchor".into(), serde_json::json!({"id": fid.0, "subpath": 0, "anchor": 1}))]);
    assert!(up.is_empty() && !t.busy(), "deleting starts no path");
    let (down, _) = click(&mut t, &cx, at(150.0, 101.0));
    assert!(matches!(&down[..], [Action::Exec(cmd, p)] if cmd == "path.addAnchor" && p["id"] == fid.0), "{down:?}");

    // Unselected paths are drawn over; the first anchor of the path being drawn closes it.
    let cx = ctx(&d, &none, &c, &l);
    assert_eq!(t.cursor(&cx, at(200.0, 100.0), m), Cursor::Pen, "unselected path");
    click(&mut t, &cx, at(300.0, 300.0));
    assert_eq!(t.cursor(&cx, at(300.0, 300.0), m), Cursor::Pen, "one anchor cannot close yet");
    click(&mut t, &cx, at(400.0, 300.0));
    assert_eq!(t.cursor(&cx, at(301.0, 301.0), m), Cursor::PenClose, "on the first anchor");
    assert_eq!(t.cursor(&cx, at(350.0, 350.0), m), Cursor::Pen, "elsewhere while drawing");
}

/// #4276: an already-selected object must not be mistaken for the new path being started on the
/// second anchor's Drag/Up (before `path.create` has run).
#[test]
fn pen_creates_a_new_path_while_another_object_is_selected() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (existing, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(50.0, 50.0, 120.0, 120.0), lid, "", ParaFormat::default()).unwrap();
    let (s, c, l) = (Selection::items(vec![existing]), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let at = |x: f64, y: f64| Point::new(x + off.x, y + off.y);
    let mut t = create("pen");
    let p1 = at(250.0, 200.0);
    let p2 = at(350.0, 200.0);
    let drag = at(380.0, 230.0);

    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p1.x, p1.y)).is_empty());
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, p1.x, p1.y)).is_empty());
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p2.x, p2.y)).is_empty());
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, drag.x, drag.y)).is_empty());
    let up = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, drag.x, drag.y));
    assert!(matches!(&up[..], [Action::Exec(cmd, _)] if cmd == "path.create"), "expected path.create, got {up:?}");

    // If selection still holds the old item (e.g. path.create did not run), the pen must not adopt it.
    let p3 = at(300.0, 300.0);
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p3.x, p3.y)).is_empty());
    let up3 = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, p3.x, p3.y));
    assert!(matches!(&up3[..], [Action::Exec(cmd, _)] if cmd == "path.create"), "must not append to previously selected item: {up3:?}");
}

#[test]
fn anchor_tools_show_pen_state_cursors() {
    let d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let p = Point::new(10.0, 10.0);
    let cursor = |id: &str| create(id).cursor(&cx, p, Mods::default());
    assert_eq!(cursor("addAnchor"), Cursor::PenAdd);
    assert_eq!(cursor("deleteAnchor"), Cursor::PenDelete);
    assert_eq!(cursor("convertDirection"), Cursor::PenConvert);
}

/// A text frame holding a 3×3 table of 80 pt columns, optionally rotated about its centre.
fn table_frame(degrees: f64) -> (Document, ItemId) {
    let mut d = Document::new(&NewDocument::default());
    let layer = d.default_layer();
    let (id, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 400.0, 400.0), layer, "", ParaFormat::default()).unwrap();
    let tid = d.alloc();
    d.story_mut(sid).unwrap().insert_table(0, designcraft_doc::Table::new(tid, 3, 3, 0, 0, 240.0));
    d.item_mut(id).unwrap().xf = designcraft_geom::Affine::rotate_about(degrees.to_radians(), Point::new(250.0, 250.0));
    (d, id)
}

/// [`table_frame`] with a `w` × `h` object anchored by `position` in cell (1, 1), which `set`
/// sets up.
fn cell_object(w: f64, h: f64, position: designcraft_doc::AnchorPosition, set: impl FnOnce(&mut designcraft_doc::Cell)) -> (Document, ItemId) {
    let (mut d, id) = table_frame(0.0);
    let sid = d.item(id).unwrap().text_frame().unwrap().story;
    let tid = *d.story(sid).unwrap().tables.keys().next().unwrap();
    let item = Item::new(ItemId(d.alloc()), d.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, w, h)));
    let cell = d.story_mut(sid).unwrap().find_table_mut(tid).unwrap().cell_mut(1, 1).unwrap();
    set(cell);
    cell.text.insert_object(0, designcraft_doc::AnchoredObject::new(item, position));
    (d, id)
}

/// An object in a cell whose text is turned is selected where it is drawn: turned with the text,
/// so its handles don't resize it.
#[test]
fn an_object_in_a_turned_cell_is_picked_where_it_is_drawn() {
    let (d, id) = cell_object(30.0, 10.0, Default::default(), |c| c.rotation = 90.0);
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let placed = crate::anchored::placed(&d, &c, &l, None);
    let [p] = placed.as_slice() else { panic!("{placed:?}") };
    let sid = d.item(id).unwrap().text_frame().unwrap().story;
    let cs = c.get(&d, sid, None);
    let cell = p.sel.cell.unwrap();
    let f = designcraft_compose::find_cell_placed(&cs, cell.table, cell.row, cell.col).unwrap();
    let o = &f.cell.text.frames[0].objects[0];
    let frame = d.parent_xf(&d.find(id).unwrap()) * d.text_xf(d.item(id).unwrap());
    let drawn = o.object.item.bounds_under(frame * f.text_xf() * designcraft_geom::Affine::translate(o.origin.to_vec2())).unwrap();
    assert!(drawn.height() > drawn.width(), "the turned text turns the 30 × 10 object: {drawn:?}");
    let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let r = p.spread_rect;
    assert!(close(r.x0, drawn.x0) && close(r.y0, drawn.y0) && close(r.x1, drawn.x1) && close(r.y1, drawn.y1), "placed at {r:?}, drawn at {drawn:?}");
    assert!(p.turned, "its handles don't resize a turned object");
}

/// An object in a header cell of a table split across two frames is picked only at its own
/// placement, not at the header's repeat in the second frame.
#[test]
fn an_object_in_a_repeated_header_cell_is_picked_only_at_its_own_placement() {
    let mut d = Document::new(&NewDocument::default());
    let layer = d.default_layer();
    let (a, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 400.0, 250.0), layer, "", ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 300.0, 400.0, 450.0), layer, "", ParaFormat::default()).unwrap();
    d.thread(a, b).unwrap();
    let tid = d.alloc();
    d.story_mut(sid).unwrap().insert_table(0, designcraft_doc::Table::new(tid, 40, 2, 1, 0, 240.0));
    let item = Item::new(ItemId(d.alloc()), layer, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 5.0)));
    let cell = d.story_mut(sid).unwrap().find_table_mut(tid).unwrap().cell_mut(0, 0).unwrap();
    cell.text.insert_object(0, designcraft_doc::AnchoredObject::new(item, Default::default()));
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let cs = c.get(&d, sid, None);
    assert!(cs.frames.get(1).is_some_and(|f| f.tables.iter().any(|t| t.cells.iter().any(|c| c.repeated))), "the header repeats in the second frame");
    let placed = crate::anchored::placed(&d, &c, &l, None);
    let [p] = placed.as_slice() else { panic!("{placed:?}") };
    assert_eq!(p.frame, a, "picked where the header is editable");
}

/// A click on the part of a cell's object outside the cell selects it only when the cell lets
/// its contents overhang; with Clip Contents to Cell that part isn't drawn.
#[test]
fn a_cell_that_clips_its_contents_hides_its_objects_overhang_from_clicks() {
    use designcraft_doc::anchored::AnchorRelative;
    let past_the_cell = designcraft_doc::AnchorPosition::Custom {
        x_relative: AnchorRelative::TextFrame,
        y_relative: AnchorRelative::TextFrame,
        x_offset: 60.0,
        y_offset: 0.0,
        object_point: 0,
        ref_point: 0,
        keep_within_column: false,
        spine_relative: false,
    };
    for clip in [false, true] {
        let (d, _) = cell_object(40.0, 10.0, past_the_cell.clone(), |c| c.clip_text = clip);
        let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
        let placed = crate::anchored::placed(&d, &c, &l, None);
        let [p] = placed.as_slice() else { panic!("clip {clip}: {placed:?}") };
        assert_eq!(p.hit_rect.width() < p.canvas_rect.width() - 1.0, clip, "clip {clip}: {p:?}");
    }
}

/// A place-cursor click on a cell of a table nested in turned cell text places into that cell.
#[test]
fn a_place_click_on_a_cell_nested_in_turned_text_places_into_it() {
    let (mut d, id) = table_frame(0.0);
    let sid = d.item(id).unwrap().text_frame().unwrap().story;
    let tid = *d.story(sid).unwrap().tables.keys().next().unwrap();
    let inner = d.alloc();
    let cell = d.story_mut(sid).unwrap().find_table_mut(tid).unwrap().cell_mut(1, 1).unwrap();
    cell.rotation = 90.0;
    cell.text.insert_table(0, designcraft_doc::Table::new(inner, 1, 1, 0, 0, 40.0));
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let mut cx = ctx(&d, &s, &c, &l);
    cx.loaded = Some((40.0, 20.0));
    let at = {
        let cs = c.get(&d, sid, None);
        let f = designcraft_compose::find_cell_placed(&cs, inner, 0, 0).expect("the nested table is composed");
        cx.item_canvas_xf(id).unwrap() * d.text_xf(d.item(id).unwrap()) * f.rect().center()
    };
    let mut t = create("placeGun");
    let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, at.x, at.y));
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, at.x, at.y));
    let [Action::Exec(cmd, p)] = a.as_slice() else { panic!("{a:?}") };
    assert_eq!((cmd.as_str(), p["table"].as_u64(), p["row"].as_u64(), p["col"].as_u64()), ("place.drop", Some(inner), Some(0), Some(0)));
}

/// In a table cell Shift+Tab goes back a cell and Esc toggles cell selection, as InDesign; out of
/// a table Tab types a tab and Esc leaves the text.
#[test]
fn type_tool_keys_in_a_table_cell() {
    let (d, id) = table_frame(0.0);
    let sid = d.item(id).unwrap().text_frame().unwrap().story;
    let table = *d.story(sid).unwrap().tables.keys().next().unwrap();
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let cell = designcraft_doc::CellAddr { table, row: 1, col: 1 };
    let s = Selection::text(designcraft_doc::TextSel { cell: Some(cell), ..designcraft_doc::TextSel::caret(sid, 0) });
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("type");
    let shift = Mods { shift: true, ..Default::default() };
    let exec = |c: &str, p: serde_json::Value| vec![Action::Exec(c.into(), p)];
    assert_eq!(t.key(&cx, ToolKey::Tab, shift), exec("table.prevCell", serde_json::json!({})));
    assert_eq!(t.key(&cx, ToolKey::Tab, Mods::default()), exec("text.insert", serde_json::json!({"text": "\t"})));
    assert_eq!(t.key(&cx, ToolKey::Escape, Mods::default()), exec("table.toggleSelection", serde_json::json!({})));
    // Out of a table, and in footnote text (addressed as a cell too).
    for cell in [None, Some(designcraft_doc::CellAddr::footnote(1))] {
        let s = Selection::text(designcraft_doc::TextSel { cell, ..designcraft_doc::TextSel::caret(sid, 0) });
        let cx = ctx(&d, &s, &c, &l);
        assert_eq!(t.key(&cx, ToolKey::Tab, shift), exec("text.insert", serde_json::json!({"text": "\t"})), "{cell:?}");
        assert!(matches!(t.key(&cx, ToolKey::Escape, Mods::default()).first(), Some(Action::SwitchTool(_))), "{cell:?}");
    }
}

/// Alt+Home jumps to the row's first cell only in a table cell; elsewhere it stays a line move.
#[test]
fn alt_home_moves_by_cell_only_inside_a_table() {
    let (d, id) = table_frame(0.0);
    let sid = d.item(id).unwrap().text_frame().unwrap().story;
    let table = *d.story(sid).unwrap().tables.keys().next().unwrap();
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let alt = Mods { alt: true, ..Default::default() };
    let mut t = create("type");
    let mut sent = |cell: Option<designcraft_doc::CellAddr>| {
        let s = Selection::text(designcraft_doc::TextSel { cell, ..designcraft_doc::TextSel::caret(sid, 0) });
        match t.key(&ctx(&d, &s, &c, &l), ToolKey::Home, alt).first() {
            Some(Action::Exec(id, _)) => id.clone(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(sent(Some(designcraft_doc::CellAddr { table, row: 1, col: 1 })), "table.moveToCell");
    assert_eq!(sent(None), "text.move");
}

#[test]
fn type_tool_drags_a_table_column_border() {
    for degrees in [0.0, 90.0] {
        let (d, id) = table_frame(degrees);
        let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
        let cx = ctx(&d, &s, &c, &l);
        let it = d.item(id).unwrap();
        let sid = it.text_frame().unwrap().story;
        let cs = c.get(&d, sid, None);
        let cell = cs.frames[0].tables[0].cell(1, 0).unwrap();
        let xf = cx.item_canvas_xf(id).unwrap() * d.text_xf(it);
        let on_border = xf * Point::new(cell.rect.x1 + 1.0, (cell.rect.y0 + cell.rect.y1) / 2.0);
        let dragged = xf * Point::new(cell.rect.x1 + 21.0, (cell.rect.y0 + cell.rect.y1) / 2.0);
        let mut t = create("type");
        let expected = if degrees == 0.0 { Cursor::ResizeH } else { Cursor::ResizeV };
        assert_eq!(t.cursor(&cx, on_border, Mods::default()), expected);
        // A click with a 1 px wobble on the border changes nothing.
        assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, on_border.x, on_border.y)).is_empty());
        assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, on_border.x + 1.0, on_border.y)).is_empty());
        assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, on_border.x + 1.0, on_border.y)).is_empty());
        // A press on the border starts a resize, not a text selection.
        assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, on_border.x, on_border.y)).is_empty());
        let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, dragged.x, dragged.y));
        assert_eq!(a[0], Action::Begin("Resize Column".into()));
        let Action::Preview(cmd, p) = &a[1] else { panic!("{a:?}") };
        assert_eq!(
            (cmd.as_str(), &p["axis"], &p["index"], &p["frame"]),
            ("table.resizeBorder", &serde_json::json!("column"), &serde_json::json!(0), &serde_json::json!(id.0))
        );
        assert!((p["delta"].as_f64().unwrap() - 20.0).abs() < 1e-6, "{p}");
        let up = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, dragged.x, dragged.y));
        assert!(matches!(up.as_slice(), [Action::Preview(cmd, _), Action::Commit] if cmd == "table.resizeBorder"), "{up:?}");
        // Esc cancels a drag in progress.
        t.pointer(&cx, &PointerEvent::new(PointerKind::Down, on_border.x, on_border.y));
        t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, dragged.x, dragged.y));
        assert_eq!(t.key(&cx, ToolKey::Escape, Mods::default()), vec![Action::Cancel]);
        assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, dragged.x, dragged.y)).is_empty());
        // Inside the cell the Type tool places the caret as usual.
        let inside = xf * Point::new(cell.rect.x0 + 20.0, (cell.rect.y0 + cell.rect.y1) / 2.0);
        let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, inside.x, inside.y));
        assert!(matches!(&a[..], [Action::Exec(cmd, _)] if cmd == "text.placeCaret"), "{a:?}");
    }
}

/// Alt pressed after the press turns a border drag's previews from resizing into adding or removing
/// columns, and releasing it mid-drag turns them back, all in one gesture measured from the press.
#[test]
fn alt_mid_drag_switches_between_resize_and_add_remove() {
    let (d, id) = table_frame(0.0);
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let it = d.item(id).unwrap();
    let cs = c.get(&d, it.text_frame().unwrap().story, None);
    let cell = cs.frames[0].tables[0].cell(1, 0).unwrap();
    let xf = cx.item_canvas_xf(id).unwrap() * d.text_xf(it);
    let at = |dx: f64| xf * Point::new(cell.rect.x1 + dx, (cell.rect.y0 + cell.rect.y1) / 2.0);
    let alt = Mods { alt: true, ..Default::default() };
    let mut t = create("type");
    let press = at(1.0);
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, press.x, press.y)).is_empty());
    let mut actions = vec![];
    for (dx, mods) in [(21.0, Mods::default()), (31.0, alt), (41.0, alt), (51.0, Mods::default())] {
        let p = at(dx);
        actions.extend(t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p.x, p.y).with_mods(mods)));
    }
    assert_eq!(actions.iter().filter(|a| matches!(a, Action::Begin(_))).count(), 1, "{actions:?}");
    let previews: Vec<_> = actions.iter().filter_map(|a| if let Action::Preview(cmd, p) = a { Some((cmd.as_str(), p)) } else { None }).collect();
    let cmds: Vec<&str> = previews.iter().map(|(cmd, _)| *cmd).collect();
    assert_eq!(cmds, ["table.resizeBorder", "table.dragTracks", "table.dragTracks", "table.resizeBorder"]);
    assert!(previews.iter().all(|(_, p)| p["axis"] == "column" && p["index"] == 0 && p["frame"] == id.0), "{previews:?}");
    let deltas: Vec<f64> = previews.iter().map(|(_, p)| p["delta"].as_f64().unwrap()).collect();
    assert!(deltas.windows(2).all(|w| w[1] > w[0]), "each preview measures from the press: {deltas:?}");
    // Alt released after the last drag event, without moving: the release resizes, not adds.
    let end = at(61.0);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, end.x, end.y).with_mods(alt));
    let up = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, end.x, end.y));
    assert!(matches!(up.as_slice(), [Action::Preview(cmd, _), Action::Commit] if cmd == "table.resizeBorder"), "{up:?}");
}

#[test]
fn type_tool_selects_table_columns_rows_and_table_from_edges() {
    for degrees in [0.0, 90.0] {
        let (mut d, id) = table_frame(degrees);
        let sid = d.item(id).unwrap().text_frame().unwrap().story;
        let tid = *d.story(sid).unwrap().tables.keys().next().unwrap();
        let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
        let cx = ctx(&d, &s, &c, &l);
        let it = d.item(id).unwrap();
        let cs = c.get(&d, sid, None);
        let frag = &cs.frames[0].tables[0];
        let xf = cx.item_canvas_xf(id).unwrap() * d.text_xf(it);
        let col_pt = |col: usize| {
            let cell = frag.cell(0, col).unwrap();
            xf * Point::new((cell.rect.x0 + cell.rect.x1) / 2.0, frag.rect.y0 - 2.0)
        };
        let row_pt = |row: usize| {
            let cell = frag.cell(row, 0).unwrap();
            xf * Point::new(frag.rect.x0 - 2.0, (cell.rect.y0 + cell.rect.y1) / 2.0)
        };
        let corner_pt = xf * Point::new(frag.rect.x0 - 3.0, frag.rect.y0 - 3.0);

        let mut t = create("type");
        assert_eq!(t.cursor(&cx, col_pt(1), Mods::default()), if degrees == 0.0 { Cursor::TableSelectS } else { Cursor::TableSelectW });
        assert_eq!(t.cursor(&cx, row_pt(1), Mods::default()), if degrees == 0.0 { Cursor::TableSelectE } else { Cursor::TableSelectS });
        assert_eq!(t.cursor(&cx, corner_pt, Mods::default()), if degrees == 0.0 { Cursor::TableSelectSe } else { Cursor::TableSelectSw });

        // Click col 1, drag to col 2, then back past anchor to col 0; release commits.
        let c1 = col_pt(1);
        let c2 = col_pt(2);
        let c0 = col_pt(0);
        assert_eq!(
            t.pointer(&cx, &PointerEvent::new(PointerKind::Down, c1.x, c1.y)),
            vec![
                Action::Begin("Select Table".into()),
                Action::Preview(
                    "table.select".into(),
                    serde_json::json!({"story": sid.0, "table": tid, "frame": id.0, "cols": [1, 1], "what": "column"})
                )
            ]
        );
        assert_eq!(
            t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, c2.x, c2.y)),
            vec![Action::Preview(
                "table.select".into(),
                serde_json::json!({"story": sid.0, "table": tid, "frame": id.0, "cols": [1, 2], "what": "column"})
            )]
        );
        assert_eq!(
            t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, c0.x, c0.y)),
            vec![Action::Preview(
                "table.select".into(),
                serde_json::json!({"story": sid.0, "table": tid, "frame": id.0, "cols": [0, 1], "what": "column"})
            )]
        );
        assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, c0.x, c0.y)), vec![Action::Commit]);

        // Row click + drag selects rows.
        let r0 = row_pt(0);
        let r2 = row_pt(2);
        assert_eq!(
            t.pointer(&cx, &PointerEvent::new(PointerKind::Down, r0.x, r0.y)),
            vec![
                Action::Begin("Select Table".into()),
                Action::Preview(
                    "table.select".into(),
                    serde_json::json!({"story": sid.0, "table": tid, "frame": id.0, "rows": [0, 0], "what": "row"})
                )
            ]
        );
        assert_eq!(
            t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, r2.x, r2.y)),
            vec![Action::Preview(
                "table.select".into(),
                serde_json::json!({"story": sid.0, "table": tid, "frame": id.0, "rows": [0, 2], "what": "row"})
            )]
        );
        assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, r2.x, r2.y)), vec![Action::Commit]);

        // Top-start corner click selects the whole table (even on rapid DoubleClick).
        assert_eq!(
            t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, corner_pt.x, corner_pt.y)),
            vec![
                Action::Begin("Select Table".into()),
                Action::Preview("table.select".into(), serde_json::json!({"story": sid.0, "table": tid, "frame": id.0, "what": "table"}))
            ]
        );
        assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, corner_pt.x, corner_pt.y)), vec![Action::Commit]);

        // With a whole column selected, clicking another column's top edge selects it instead of starting cell_drag;
        // Shift+click extends from the selected column.
        let col0_sel = Selection {
            cells: Some(designcraft_doc::TableSel { story: sid, table: tid, range: designcraft_doc::CellRange::new(0, 0, 2, 0) }),
            text: Some(designcraft_doc::TextSel::caret(sid, 0)),
            ..Default::default()
        };
        let cx_sel = ctx(&d, &col0_sel, &c, &l);
        assert_eq!(
            t.pointer(&cx_sel, &PointerEvent::new(PointerKind::Down, c2.x, c2.y)),
            vec![
                Action::Begin("Select Table".into()),
                Action::Preview(
                    "table.select".into(),
                    serde_json::json!({"story": sid.0, "table": tid, "frame": id.0, "cols": [2, 2], "what": "column"})
                )
            ]
        );
        assert_eq!(t.pointer(&cx_sel, &PointerEvent::new(PointerKind::Up, c2.x, c2.y)), vec![Action::Commit]);
        let shift = Mods { shift: true, ..Mods::default() };
        assert_eq!(
            t.pointer(&cx_sel, &PointerEvent::new(PointerKind::Down, c2.x, c2.y).with_mods(shift)),
            vec![
                Action::Begin("Select Table".into()),
                Action::Preview(
                    "table.select".into(),
                    serde_json::json!({"story": sid.0, "table": tid, "frame": id.0, "cols": [0, 2], "what": "column"})
                )
            ]
        );
        assert_eq!(t.pointer(&cx_sel, &PointerEvent::new(PointerKind::Up, c2.x, c2.y)), vec![Action::Commit]);

        // Locked text frame still allows selecting columns/rows/table from edges, while inner borders stay inactive.
        d.item_mut(id).unwrap().locked = true;
        let cx_locked = ctx(&d, &s, &c, &l);
        assert_eq!(t.cursor(&cx_locked, col_pt(0), Mods::default()), if degrees == 0.0 { Cursor::TableSelectS } else { Cursor::TableSelectW });
        let border_pt =
            xf * Point::new(frag.cell(1, 0).unwrap().rect.x1, (frag.cell(1, 0).unwrap().rect.y0 + frag.cell(1, 0).unwrap().rect.y1) / 2.0);
        assert_eq!(t.cursor(&cx_locked, border_pt, Mods::default()), Cursor::Text);
    }

    // RTL table: start edge is physical right, top-right corner points south-west.
    let (mut d, id) = table_frame(0.0);
    let sid = d.item(id).unwrap().text_frame().unwrap().story;
    let tid = *d.story(sid).unwrap().tables.keys().next().unwrap();
    std::sync::Arc::make_mut(d.story_mut(sid).unwrap().tables.get_mut(&tid).unwrap()).options.direction = designcraft_doc::TextDirection::RightToLeft;
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let it = d.item(id).unwrap();
    let cs = c.get(&d, sid, None);
    let frag = &cs.frames[0].tables[0];
    let xf = cx.item_canvas_xf(id).unwrap() * d.text_xf(it);
    let mut t = create("type");
    let rtl_row = xf * Point::new(frag.rect.x1 + 2.0, (frag.cell(1, 0).unwrap().rect.y0 + frag.cell(1, 0).unwrap().rect.y1) / 2.0);
    let rtl_corner = xf * Point::new(frag.rect.x1 + 3.0, frag.rect.y0 - 3.0);
    assert_eq!(t.cursor(&cx, rtl_row, Mods::default()), Cursor::TableSelectW);
    assert_eq!(t.cursor(&cx, rtl_corner, Mods::default()), Cursor::TableSelectSw);
    assert_eq!(
        t.pointer(&cx, &PointerEvent::new(PointerKind::Down, rtl_row.x, rtl_row.y)),
        vec![
            Action::Begin("Select Table".into()),
            Action::Preview("table.select".into(), serde_json::json!({"story": sid.0, "table": tid, "frame": id.0, "rows": [1, 1], "what": "row"}))
        ]
    );
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, rtl_row.x, rtl_row.y)), vec![Action::Commit]);

    assert_overflow_table_edge_selection();
    assert_edge_escape_and_doubleclick_border();
}

fn assert_overflow_table_edge_selection() {
    // Table wider than its text frame: columns extending past the frame still hit while front items occlude them.
    let mut od = Document::new(&NewDocument::default());
    let olid = od.default_layer();
    let (oid, osid) = od.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 200.0, 400.0), olid, "", ParaFormat::default()).unwrap();
    let otid = od.alloc();
    od.story_mut(osid).unwrap().insert_table(0, designcraft_doc::Table::new(otid, 3, 3, 0, 0, 240.0));
    let behind = ItemId(od.alloc());
    od.insert_item(SpreadRef::Doc(0), Item::new(behind, olid, Shape::Rectangle, shapes::rectangle(Rect::new(220.0, 60.0, 380.0, 140.0))), Some(0))
        .unwrap();
    let (os, oc, ol) = (Selection::default(), Cache::new(), CanvasLayout::new(&od, false));
    let ocx = ctx(&od, &os, &oc, &ol);
    let oit = od.item(oid).unwrap();
    let ocs = oc.get(&od, osid, None);
    let ofrag = &ocs.frames[0].tables[0];
    let oxf = ocx.item_canvas_xf(oid).unwrap() * od.text_xf(oit);
    let over_col2 = oxf * Point::new(ofrag.cell(0, 2).unwrap().rect.center().x, ofrag.rect.y0 - 2.0);
    assert!(over_col2.x > 250.0, "column 2 extends beyond the 100 pt frame: {over_col2:?}");
    let mut t = create("type");
    assert_eq!(t.cursor(&ocx, over_col2, Mods::default()), Cursor::TableSelectS);
    assert_eq!(
        t.pointer(&ocx, &PointerEvent::new(PointerKind::Down, over_col2.x, over_col2.y)),
        vec![
            Action::Begin("Select Table".into()),
            Action::Preview(
                "table.select".into(),
                serde_json::json!({"story": osid.0, "table": otid, "frame": oid.0, "cols": [2, 2], "what": "column"})
            )
        ]
    );
    assert_eq!(t.pointer(&ocx, &PointerEvent::new(PointerKind::Up, over_col2.x, over_col2.y)), vec![Action::Commit]);

    let front = ItemId(od.alloc());
    od.insert_item(SpreadRef::Doc(0), Item::new(front, olid, Shape::Rectangle, shapes::rectangle(Rect::new(220.0, 60.0, 380.0, 140.0))), None)
        .unwrap();
    let ocx_front = ctx(&od, &os, &oc, &ol);
    assert_eq!(t.cursor(&ocx_front, over_col2, Mods::default()), Cursor::Text);
    let occluded = t.pointer(&ocx_front, &PointerEvent::new(PointerKind::Down, over_col2.x, over_col2.y));
    assert!(
        !occluded.iter().any(|a| matches!(a, Action::Begin(l) if l == "Select Table")
            || matches!(a, Action::Preview(cmd, _) | Action::Exec(cmd, _) if cmd == "table.select")),
        "occluded edge must not trigger table.select: {occluded:?}"
    );
    let _ = t.pointer(&ocx_front, &PointerEvent::new(PointerKind::Up, over_col2.x, over_col2.y));
}

fn assert_edge_escape_and_doubleclick_border() {
    for degrees in [0.0, 90.0] {
        let (d, id) = table_frame(degrees);
        let sid = d.item(id).unwrap().text_frame().unwrap().story;
        let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
        let cx = ctx(&d, &s, &c, &l);
        let it = d.item(id).unwrap();
        let cs = c.get(&d, sid, None);
        let frag = &cs.frames[0].tables[0];
        let xf = cx.item_canvas_xf(id).unwrap() * d.text_xf(it);

        let mut t = create("type");
        if degrees == 0.0 {
            let c0 = xf * Point::new(frag.cell(0, 0).unwrap().rect.center().x, frag.rect.y0 - 2.0);
            let c2 = xf * Point::new(frag.cell(0, 2).unwrap().rect.center().x, frag.rect.y0 - 2.0);
            let start = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, c0.x, c0.y));
            assert!(matches!(start.as_slice(), [Action::Begin(_), Action::Preview(cmd, _)] if cmd == "table.select"));
            let dragged = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, c2.x, c2.y));
            assert!(matches!(dragged.as_slice(), [Action::Preview(cmd, _)] if cmd == "table.select"));
            assert_eq!(t.key(&cx, ToolKey::Escape, Mods::default()), vec![Action::Cancel]);
            assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, c2.x, c2.y)).is_empty());
        }

        // DoubleClick where hover shows a column border resize cursor must not start edge selection.
        let border_top = xf * Point::new(frag.cell(0, 0).unwrap().rect.x1, frag.rect.y0 + 1.0);
        let expected_cursor = if degrees == 0.0 { Cursor::ResizeH } else { Cursor::ResizeV };
        assert_eq!(t.cursor(&cx, border_top, Mods::default()), expected_cursor);
        let dbl = t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, border_top.x, border_top.y));
        assert!(
            !dbl.iter().any(|a| matches!(a, Action::Begin(l) if l == "Select Table")
                || matches!(a, Action::Preview(cmd, _) | Action::Exec(cmd, _) if cmd == "table.select")),
            "DoubleClick on border must not emit table.select: {dbl:?}"
        );
        let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, border_top.x, border_top.y));
    }
}

#[test]
fn eyedropper_samples_a_placed_image_and_matches_other_objects() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let photo = ItemId(d.alloc());
    let mut it = Item::new(photo, lid, Shape::Rectangle, shapes::rectangle(Rect::new(100.0, 100.0, 200.0, 200.0)));
    it.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: designcraft_doc::AssetId(1),
        size: (100.0, 100.0),
        xf: designcraft_geom::Affine::translate((0.0, 0.0)),
        clip: None,
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    });
    d.assets.insert(
        designcraft_doc::AssetId(1),
        std::sync::Arc::new(designcraft_doc::Asset {
            id: designcraft_doc::AssetId(1),
            name: "photo.png".into(),
            mime: "image/png".into(),
            link: None,
            link_fingerprint: None,
            link_relative: None,
            link_hash: None,
            storage: Default::default(),
            proxy: None,
            role: Default::default(),
            data: designcraft_doc::AssetData::embedded(vec![]),
            pixels: Some((100, 100)),
            page: 0,
            pdf_crop: Default::default(),
            pdf_box: None,
            pdf_recorded_box: None,
            auto_embedded: false,
        }),
    );
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    // An unfilled text frame over part of the photo lets it show through.
    d.add_text_frame(SpreadRef::Doc(0), Rect::new(150.0, 150.0, 250.0, 250.0), lid, "x", ParaFormat::default()).unwrap();
    let swatch = add_rect(&mut d, Rect::new(300.0, 100.0, 350.0, 150.0));
    d.item_mut(swatch).unwrap().fill.swatch = "[Black]".into();
    let target = add_rect(&mut d, Rect::new(400.0, 100.0, 450.0, 150.0));
    // The photo's layer is locked: sampling it still works.
    d.layers.iter_mut().for_each(|l| l.locked = true);
    let s = Selection { items: vec![target], ..Default::default() };
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("eyedropper");
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 120.0 + off.x, 130.0 + off.y));
    let sample = |x: f64, y: f64| Action::Exec("color.sample".into(), serde_json::json!({"at": [x, y], "spread": {"kind": "doc", "index": 0}}));
    assert_eq!(a, vec![sample(120.0, 130.0)]);
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 180.0 + off.x, 180.0 + off.y));
    assert_eq!(a, vec![sample(180.0, 180.0)], "through the text frame");
    // With the toolbox's Stroke box in front, the colour goes to the stroke (a line has no fill).
    let mut cx_stroke = ctx(&d, &s, &c, &l);
    cx_stroke.stroke_in_front = true;
    let a = t.pointer(&cx_stroke, &PointerEvent::new(PointerKind::Down, 120.0 + off.x, 130.0 + off.y));
    assert_eq!(
        a,
        vec![Action::Exec(
            "color.sample".into(),
            serde_json::json!({"at": [120.0, 130.0], "spread": {"kind": "doc", "index": 0}, "target": "stroke"})
        )]
    );
    // A filled object is matched as before (here on a locked layer: not reachable, so nothing).
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 320.0 + off.x, 120.0 + off.y)).is_empty());
    let mut d2 = d.clone();
    d2.layers.iter_mut().for_each(|l| l.locked = false);
    let cx = ctx(&d2, &s, &c, &l);
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 320.0 + off.x, 120.0 + off.y));
    assert_eq!(a, vec![Action::Exec("object.matchAttributes".into(), serde_json::json!({"from": swatch.0}))]);
    // An image the pointer can reach names its frame, whose attributes apply where no pixel shows.
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 120.0 + off.x, 130.0 + off.y));
    let sampled = serde_json::json!({"at": [120.0, 130.0], "spread": {"kind": "doc", "index": 0}, "matchFrom": photo.0});
    assert_eq!(a, vec![Action::Exec("color.sample".into(), sampled)]);
    // Vector graphics and missing assets must retain the ordinary attribute-matching path.
    for mime in ["application/pdf", "application/postscript", "image/svg+xml", "application/octet-stream"] {
        std::sync::Arc::make_mut(d2.assets.get_mut(&designcraft_doc::AssetId(1)).unwrap()).mime = mime.into();
        let cx = ctx(&d2, &s, &c, &l);
        let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 120.0 + off.x, 130.0 + off.y));
        assert_eq!(a, vec![Action::Exec("object.matchAttributes".into(), serde_json::json!({"from": photo.0}))], "{mime}");
    }
    d2.assets.clear();
    let cx = ctx(&d2, &s, &c, &l);
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 120.0 + off.x, 130.0 + off.y));
    assert_eq!(a, vec![Action::Exec("object.matchAttributes".into(), serde_json::json!({"from": photo.0}))]);
}

#[test]
fn double_clicking_a_handle_fits_the_frame_to_its_content_along_that_side() {
    let mut d = Document::new(&NewDocument::default());
    let id = add_rect(&mut d, Rect::new(100.0, 100.0, 300.0, 200.0));
    let s = Selection { items: vec![id], ..Default::default() };
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("selection");
    for ((x, y), axis, rf) in [((300.0, 200.0), "both", 0), ((200.0, 200.0), "height", 1), ((300.0, 150.0), "width", 3)] {
        let a = t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, x + off.x, y + off.y));
        assert_eq!(a, vec![Action::Exec("object.fit".into(), serde_json::json!({"mode": "fitFrameToContent", "axis": axis, "ref": rf}))], "{axis}");
    }
}

#[test]
fn fitting_handle_axes_follow_spread_and_frame_rotation() {
    for spread_turn in 0..4 {
        for frame_turn in 0..4 {
            let mut d = Document::new(&NewDocument::default());
            let id = add_rect(&mut d, Rect::new(100.0, 100.0, 300.0, 200.0));
            d.item_mut(id).unwrap().xf = designcraft_geom::Affine::rotate(f64::from(frame_turn) * std::f64::consts::FRAC_PI_2);
            Arc::make_mut(&mut d.spreads[0]).pages[0].view_rotation = spread_turn;
            let s = Selection { items: vec![id], ..Default::default() };
            let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
            let cx = ctx(&d, &s, &c, &l);
            let b = cx.selection_bounds().unwrap();
            let mut t = create("selection");
            let total_turn = ((spread_turn + frame_turn) % 4) as usize;
            let swapped = total_turn % 2 == 1;
            let expected = [
                (1, if swapped { "width" } else { "height" }, [7, 5, 1, 3][total_turn]),
                (3, if swapped { "height" } else { "width" }, [3, 7, 5, 1][total_turn]),
                (4, "both", [0, 6, 8, 2][total_turn]),
            ];
            for (index, axis, rf) in expected {
                let p = select::handles(b)[index];
                let a = t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, p.x, p.y));
                assert_eq!(
                    a,
                    vec![Action::Exec("object.fit".into(), serde_json::json!({"mode": "fitFrameToContent", "axis": axis, "ref": rf}))],
                    "spread={spread_turn}, frame={frame_turn}, handle={index}"
                );
            }
        }
    }
}

#[test]
fn double_clicking_top_and_rotated_handles_sets_opposite_ref() {
    let mut d = Document::new(&NewDocument::default());
    let id = add_rect(&mut d, Rect::new(100.0, 100.0, 300.0, 200.0));
    let s = Selection { items: vec![id], ..Default::default() };
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("selection");
    // Handle 1 (top) fixes bottom-center (7); TL (0) fixes BR (8); L (7) fixes right-center (5).
    for (handle, axis, rf) in [(1, "height", 7), (0, "both", 8), (2, "both", 6), (7, "width", 5)] {
        let p = select::handles(Rect::new(100.0 + off.x, 100.0 + off.y, 300.0 + off.x, 200.0 + off.y))[handle];
        let a = t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, p.x, p.y));
        assert_eq!(
            a,
            vec![Action::Exec("object.fit".into(), serde_json::json!({"mode": "fitFrameToContent", "axis": axis, "ref": rf}))],
            "handle={handle}"
        );
    }
    // Rotating the frame 180 deg maps canvas top (1) to local bottom, so local top (1) stays fixed.
    d.item_mut(id).unwrap().xf = designcraft_geom::Affine::rotate(std::f64::consts::PI);
    let cx = ctx(&d, &s, &c, &l);
    let b = cx.selection_bounds().unwrap();
    let top = select::handles(b)[1];
    assert_eq!(
        t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, top.x, top.y)),
        vec![Action::Exec("object.fit".into(), serde_json::json!({"mode": "fitFrameToContent", "axis": "height", "ref": 1}))]
    );
    // Mixed rotations in one selection omit `ref` so each frame uses its own default.
    let other = add_rect(&mut d, Rect::new(100.0, 100.0, 300.0, 200.0));
    let s2 = Selection { items: vec![id, other], ..Default::default() };
    let cx2 = ctx(&d, &s2, &c, &l);
    let b2 = cx2.selection_bounds().unwrap();
    let top2 = select::handles(b2)[1];
    assert_eq!(
        t.pointer(&cx2, &PointerEvent::new(PointerKind::DoubleClick, top2.x, top2.y)),
        vec![Action::Exec("object.fit".into(), serde_json::json!({"mode": "fitFrameToContent", "axis": "height"}))]
    );
}

#[test]
fn double_clicking_handles_on_sheared_frame_keeps_axis_and_opposite_ref() {
    let mut d = Document::new(&NewDocument::default());
    let id = add_rect(&mut d, Rect::new(100.0, 100.0, 300.0, 200.0));
    let shear = designcraft_geom::Affine::new([1.0, 0.0, 60.0_f64.to_radians().tan(), 1.0, 0.0, 0.0]);
    d.item_mut(id).unwrap().xf = shear;
    let s = Selection { items: vec![id], ..Default::default() };
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    // A sheared frame's handles sit on its own box.
    let on_frame = |xf| select::handles(Rect::new(100.0, 100.0, 300.0, 200.0)).map(|h| l.xf(SpreadRef::Doc(0)) * xf * h);
    let mut t = create("selection");
    // A 60° horizontal shear keeps local X horizontal, so top/bottom still fit height and
    // left/right still fit width, with each handle pinning its opposite local side.
    for (handle, axis, rf) in [(1, "height", 7), (5, "height", 1), (7, "width", 5), (3, "width", 3), (0, "both", 8)] {
        let p = on_frame(shear)[handle];
        assert_eq!(
            t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, p.x, p.y)),
            vec![Action::Exec("object.fit".into(), serde_json::json!({"mode": "fitFrameToContent", "axis": axis, "ref": rf}))],
            "sheared handle={handle}"
        );
    }
    // 90° clockwise rotation combined with 60° horizontal shear maps local X vertically.
    let turned = designcraft_geom::Affine::rotate(std::f64::consts::FRAC_PI_2) * shear;
    d.item_mut(id).unwrap().xf = turned;
    let cx = ctx(&d, &s, &c, &l);
    // Its own left handle is now at the top, its own top handle on the right.
    for (handle, axis, rf) in [(7, "width", 5), (1, "height", 7)] {
        let p = on_frame(turned)[handle];
        assert_eq!(
            t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, p.x, p.y)),
            vec![Action::Exec("object.fit".into(), serde_json::json!({"mode": "fitFrameToContent", "axis": axis, "ref": rf}))],
            "rotated+sheared handle={handle}"
        );
    }
}

#[test]
fn double_clicking_handle_on_mixed_orientation_selection_declines_ambiguous_axes() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (upright, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 300.0, 200.0), lid, "A", ParaFormat::default()).unwrap();
    let (upright2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 100.0, 520.0, 200.0), lid, "B", ParaFormat::default()).unwrap();
    let (rot90, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 250.0, 300.0, 350.0), lid, "C", ParaFormat::default()).unwrap();
    d.item_mut(rot90).unwrap().xf = designcraft_geom::Affine::rotate(std::f64::consts::FRAC_PI_2);
    let (rot90_2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 250.0, 520.0, 350.0), lid, "D", ParaFormat::default()).unwrap();
    d.item_mut(rot90_2).unwrap().xf = designcraft_geom::Affine::rotate(std::f64::consts::FRAC_PI_2);
    let (rot180, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 400.0, 300.0, 500.0), lid, "E", ParaFormat::default()).unwrap();
    d.item_mut(rot180).unwrap().xf = designcraft_geom::Affine::rotate(std::f64::consts::PI);
    let singular = add_rect(&mut d, Rect::new(320.0, 400.0, 520.0, 500.0));
    d.item_mut(singular).unwrap().xf = designcraft_geom::Affine::scale(0.0);

    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let mut t = create("selection");

    // Mixed 0° + 90° selection: every side handle needs different local axes, so both selection
    // orders decline the ambiguous fit (without falling through to text editing), while corners
    // still share axis="both" and omit `ref`.
    for items in [vec![upright, rot90], vec![rot90, upright]] {
        let s = Selection { items: items.clone(), ..Default::default() };
        let cx = ctx(&d, &s, &c, &l);
        let b = cx.selection_bounds().unwrap();
        for handle in [1, 3, 5, 7] {
            let p = select::handles(b)[handle];
            assert!(
                t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, p.x, p.y)).is_empty(),
                "expected decline for order={items:?} handle={handle}"
            );
            assert!(
                t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p.x, p.y).with_clicks(2)).is_empty(),
                "expected decline on second press for order={items:?} handle={handle}"
            );
        }
        let tl = select::handles(b)[0];
        assert_eq!(
            t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, tl.x, tl.y)),
            vec![Action::Exec("object.fit".into(), serde_json::json!({"mode": "fitFrameToContent", "axis": "both"}))],
            "corner handle for order={items:?}"
        );
    }

    // Mixed 0° + 180° selection shares axis="height" on the top handle in both selection orders,
    // omitting `ref` because opposite edges differ.
    for items in [vec![upright, rot180], vec![rot180, upright]] {
        let s = Selection { items: items.clone(), ..Default::default() };
        let cx = ctx(&d, &s, &c, &l);
        let top = select::handles(cx.selection_bounds().unwrap())[1];
        assert_eq!(
            t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, top.x, top.y)),
            vec![Action::Exec("object.fit".into(), serde_json::json!({"mode": "fitFrameToContent", "axis": "height"}))],
            "0+180 order={items:?}"
        );
    }

    // Matching multi-selections keep both axis and opposite `ref`.
    for (items, axis, rf) in [(vec![upright, upright2], "height", 7), (vec![rot90, rot90_2], "width", 5)] {
        let s = Selection { items: items.clone(), ..Default::default() };
        let cx = ctx(&d, &s, &c, &l);
        let top = select::handles(cx.selection_bounds().unwrap())[1];
        assert_eq!(
            t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, top.x, top.y)),
            vec![Action::Exec("object.fit".into(), serde_json::json!({"mode": "fitFrameToContent", "axis": axis, "ref": rf}))],
            "same-orientation multi-select {items:?}"
        );
    }

    // A degenerate transform alongside a valid frame also declines side handles in both orders.
    for items in [vec![upright, singular], vec![singular, upright]] {
        let s = Selection { items: items.clone(), ..Default::default() };
        let cx = ctx(&d, &s, &c, &l);
        let top = select::handles(cx.selection_bounds().unwrap())[1];
        assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, top.x, top.y)).is_empty(), "degenerate mixed order={items:?}");
    }
}

#[test]
fn pen_continues_an_open_path_from_either_end_point() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let anchors = vec![
        designcraft_geom::Anchor::corner(Point::new(100.0, 100.0)),
        designcraft_geom::Anchor {
            p: Point::new(200.0, 100.0),
            h_in: Point::new(170.0, 80.0),
            h_out: Point::new(230.0, 120.0),
            kind: designcraft_geom::AnchorKind::Smooth,
        },
    ];
    let mut it = Item::new(id, lid, Shape::Path, designcraft_geom::PathData::single(designcraft_geom::SubPath::new(anchors, false)));
    it.stroke = Stroke::default();
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let at = |x: f64, y: f64| (x + off.x, y + off.y);
    let ev = |k: PointerKind, (x, y): (f64, f64)| PointerEvent::new(k, x, y);
    let mut t = create("pen");
    // The cursor says the end point continues the path; elsewhere it's the plain pen.
    assert_eq!(t.cursor(&cx, Point::new(at(200.0, 100.0).0, at(200.0, 100.0).1), Mods::default()), Cursor::PenContinue);
    assert_eq!(t.cursor(&cx, Point::new(at(150.0, 300.0).0, at(150.0, 300.0).1), Mods::default()), Cursor::Pen);
    // Clicking the last anchor adds nothing yet; the next click appends to that path.
    assert!(t.pointer(&cx, &ev(PointerKind::Down, at(200.0, 100.0))).is_empty());
    assert!(t.pointer(&cx, &ev(PointerKind::Up, at(200.0, 100.0))).is_empty(), "a click on the end point changes nothing");
    t.pointer(&cx, &ev(PointerKind::Down, at(300.0, 200.0)));
    let a = t.pointer(&cx, &ev(PointerKind::Up, at(300.0, 200.0)));
    let [Action::Exec(cmd, p)] = a.as_slice() else { panic!("{a:?}") };
    assert_eq!((cmd.as_str(), p["id"].as_u64(), p["subpath"].as_u64()), ("path.appendAnchor", Some(id.0), Some(0)));
    assert_eq!((p["anchor"]["p"][0].as_f64(), p["anchor"]["p"][1].as_f64()), (Some(300.0), Some(200.0)));
    // Clicking the first anchor of the other end closes it.
    let a = t.pointer(&cx, &ev(PointerKind::Down, at(100.0, 100.0)));
    assert_eq!(a, vec![Action::Exec("path.close".into(), serde_json::json!({"id": id.0, "subpath": 0}))]);
    assert!(t.pointer(&cx, &ev(PointerKind::Up, at(100.0, 100.0))).is_empty());
    // From the first anchor the path keeps its direction (arrowheads stay on their ends, and a
    // press then Esc leaves nothing to undo): a drag there sets the first anchor's direction
    // lines, and new anchors go before it.
    let mut t = create("pen");
    assert!(t.pointer(&cx, &ev(PointerKind::Down, at(100.0, 100.0))).is_empty());
    t.pointer(&cx, &ev(PointerKind::Drag, at(80.0, 140.0)));
    let a = t.pointer(&cx, &ev(PointerKind::Up, at(80.0, 140.0)));
    assert_eq!(
        a,
        vec![Action::Exec(
            "path.setAnchor".into(),
            serde_json::json!({"id": id.0, "subpath": 0, "anchor": "first", "in": [80.0, 140.0], "out": [120.0, 60.0]})
        )]
    );
    t.pointer(&cx, &ev(PointerKind::Down, at(20.0, 200.0)));
    t.pointer(&cx, &ev(PointerKind::Drag, at(40.0, 220.0)));
    let a = t.pointer(&cx, &ev(PointerKind::Up, at(40.0, 220.0)));
    let [Action::Exec(cmd, p)] = a.as_slice() else { panic!("{a:?}") };
    assert_eq!((cmd.as_str(), p["at"].as_str(), p["subpath"].as_u64()), ("path.appendAnchor", Some("start"), Some(0)));
    assert_eq!(p["anchor"], serde_json::json!({"p": [20.0, 200.0], "in": [40.0, 220.0], "out": [0.0, 180.0]}));
    let mut t = create("pen");
    assert!(t.pointer(&cx, &ev(PointerKind::Down, at(100.0, 100.0))).is_empty());
    assert!(t.pointer(&cx, &ev(PointerKind::Up, at(100.0, 100.0))).is_empty());
    assert!(t.key(&cx, ToolKey::Escape, Mods::default()).iter().all(|a| !matches!(a, Action::Exec(c, _) if c.starts_with("path."))));
    // Closed paths and locked paths aren't continued.
    let mut d2 = d.clone();
    d2.item_mut(id).unwrap().locked = true;
    let cx = ctx(&d2, &s, &c, &l);
    let t = create("pen");
    assert_eq!(t.cursor(&cx, Point::new(at(200.0, 100.0).0, at(200.0, 100.0).1), Mods::default()), Cursor::Pen);
}

#[test]
fn pen_over_a_selected_open_paths_end_point_continues_it() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let anchors = vec![
        designcraft_geom::Anchor::corner(Point::new(100.0, 100.0)),
        designcraft_geom::Anchor::corner(Point::new(200.0, 100.0)),
        designcraft_geom::Anchor::corner(Point::new(200.0, 200.0)),
    ];
    let mut it = Item::new(id, lid, Shape::Path, designcraft_geom::PathData::single(designcraft_geom::SubPath::new(anchors, false)));
    it.stroke = Stroke::default();
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let (s, c, l) = (Selection::items(vec![id]), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let at = |x: f64, y: f64| Point::new(x + off.x, y + off.y);
    let mut t = create("pen");
    // The end point wins over deleting the selected path's anchor; a middle anchor still deletes.
    assert_eq!(t.cursor(&cx, at(200.0, 200.0), Mods::default()), Cursor::PenContinue);
    assert_eq!(t.cursor(&cx, at(200.0, 100.0), Mods::default()), Cursor::PenDelete);
    let p = at(200.0, 200.0);
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p.x, p.y)).is_empty(), "no anchor is deleted");
    assert!(t.busy(), "the path is being continued");
}

/// Continuing a path from an end point and dragging its direction lines previews the segment the
/// drag reshapes: from the anchor joined to that end point, not from the path's other end, from
/// either end (#1438).
#[test]
fn pen_previews_the_segment_joined_to_a_continued_end_point() {
    use designcraft_geom::{BezPath, PathEl};
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let anchors = vec![
        designcraft_geom::Anchor::corner(Point::new(100.0, 100.0)),
        designcraft_geom::Anchor::corner(Point::new(200.0, 100.0)),
        designcraft_geom::Anchor::corner(Point::new(200.0, 200.0)),
    ];
    let mut it = Item::new(id, lid, Shape::Path, designcraft_geom::PathData::single(designcraft_geom::SubPath::new(anchors, false)));
    it.stroke = Stroke::default();
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let (s, c, l) = (Selection::items(vec![id]), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let xf = l.xf(SpreadRef::Doc(0));
    let near = |a: Point, b: Point| (a - b).hypot() < 1e-6;
    let solid = |t: &dyn Tool| -> Vec<BezPath> {
        t.overlays(&cx)
            .into_iter()
            .filter_map(|o| match o {
                Overlay::Path { path, dashed: false, .. } => Some(path),
                _ => None,
            })
            .collect()
    };
    for (end, joined, far) in [((200.0, 200.0), (200.0, 100.0), (100.0, 100.0)), ((100.0, 100.0), (200.0, 100.0), (200.0, 200.0))] {
        let mut t = create("pen");
        let p = xf * Point::new(end.0, end.1);
        t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p.x, p.y));
        t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p.x + 30.0, p.y + 30.0));
        let [path] = &solid(&*t)[..] else { panic!("one segment preview from {end:?}: {:?}", t.overlays(&cx)) };
        match path.elements() {
            [PathEl::MoveTo(a), PathEl::CurveTo(_, _, b)] => {
                assert!(near(*a, xf * Point::new(joined.0, joined.1)), "from the anchor joined to {end:?}, not the other end {far:?}: {a:?}");
                assert!(near(*b, p), "to the end point being reshaped: {b:?}");
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn the_selection_tool_drags_a_path_type_bracket_along_its_path() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let line = designcraft_geom::PathData::single(designcraft_geom::SubPath::new(
        vec![designcraft_geom::Anchor::corner(Point::new(100.0, 300.0)), designcraft_geom::Anchor::corner(Point::new(500.0, 300.0))],
        false,
    ));
    let mut it = Item::new(id, lid, Shape::GraphicLine, line);
    let sid = designcraft_doc::StoryId(d.alloc());
    let mut tf = designcraft_doc::TextFrame { story: sid, options: Default::default() };
    tf.options.path = Some(designcraft_doc::PathType { start: 40.0, end: Some(300.0), ..Default::default() });
    it.content = designcraft_doc::Content::Text(tf);
    let mut st = designcraft_doc::Story::with_text(sid, "On the line", Default::default());
    st.frames = vec![id];
    d.stories.insert(sid, Arc::new(st));
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let at = |x: f64, y: f64| Point::new(x + off.x, y + off.y);
    let ev = |k: PointerKind, p: Point| PointerEvent::new(k, p.x, p.y);
    // Not selected: no brackets.
    let none = Selection::default();
    assert!(create("selection").overlays(&ctx(&d, &none, &c, &l)).is_empty());
    let s = Selection { items: vec![id], ..Default::default() };
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("selection");
    // Both brackets drawn across the path at 140 and 400 (a line and a tick each).
    let o = t.overlays(&cx);
    let xs: Vec<f64> = o.iter().filter_map(|o| if let Overlay::Line { a, b, .. } = o { (a.x == b.x).then_some(a.x - off.x) } else { None }).collect();
    assert_eq!(xs, [140.0, 400.0], "{o:?}");
    assert_eq!(t.cursor(&cx, at(140.0, 300.0), Mods::default()), Cursor::PathBracket);
    assert_ne!(t.cursor(&cx, at(250.0, 300.0), Mods::default()), Cursor::PathBracket);
    // Drag the start bracket: its distance along the path follows the pointer, off the path too.
    assert_eq!(t.pointer(&cx, &ev(PointerKind::Down, at(140.0, 301.0))), vec![Action::Begin("Move Bracket".into())]);
    let a = t.pointer(&cx, &ev(PointerKind::Drag, at(220.0, 330.0)));
    let [Action::Preview(cmd, p)] = a.as_slice() else { panic!("{a:?}") };
    assert_eq!((cmd.as_str(), p["id"].as_u64()), ("type.pathOptions", Some(id.0)));
    assert!((p["start"].as_f64().unwrap() - 120.0).abs() < 1e-6, "{p}");
    assert_eq!(t.pointer(&cx, &ev(PointerKind::Up, at(220.0, 330.0))), vec![Action::Commit]);
    // The end bracket.
    t.pointer(&cx, &ev(PointerKind::Down, at(400.0, 300.0)));
    let a = t.pointer(&cx, &ev(PointerKind::Drag, at(450.0, 290.0)));
    let [Action::Preview(_, p)] = a.as_slice() else { panic!("{a:?}") };
    assert!((p["end"].as_f64().unwrap() - 350.0).abs() < 1e-6, "{p}");
}

#[test]
fn direct_selection_drags_the_end_anchors_of_type_on_a_path() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let line = designcraft_geom::PathData::single(designcraft_geom::SubPath::new(
        vec![designcraft_geom::Anchor::corner(Point::new(100.0, 300.0)), designcraft_geom::Anchor::corner(Point::new(500.0, 300.0))],
        false,
    ));
    let mut it = Item::new(id, lid, Shape::GraphicLine, line);
    let sid = designcraft_doc::StoryId(d.alloc());
    let mut tf = designcraft_doc::TextFrame { story: sid, options: Default::default() };
    // The default brackets: on the first and last anchors.
    tf.options.path = Some(designcraft_doc::PathType::default());
    it.content = designcraft_doc::Content::Text(tf);
    let mut st = designcraft_doc::Story::with_text(sid, "On the line", Default::default());
    st.frames = vec![id];
    d.stories.insert(sid, Arc::new(st));
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let off = l.xf(SpreadRef::Doc(0)).translation();
    let s = Selection { items: vec![id], content: true, ..Default::default() };
    let cx = ctx(&d, &s, &c, &l);
    for x in [100.0, 500.0] {
        let p = Point::new(x + off.x, 300.0 + off.y);
        let mut direct = create("directSelection");
        assert_ne!(direct.cursor(&cx, p, Mods::default()), Cursor::PathBracket, "anchor at {x}");
        // The press selects that anchor point and starts moving it.
        let a = direct.pointer(&cx, &PointerEvent::new(PointerKind::Down, p.x, p.y));
        assert!(
            matches!(a.first(), Some(Action::Exec(cmd, p)) if cmd == "selection.set" && p["anchors"].as_array().map(Vec::len) == Some(1)),
            "{a:?}"
        );
        assert_eq!(a.last(), Some(&Action::Begin("Move Anchor".into())));
    }
}

#[test]
fn a_selected_graphics_own_handles_resize_it_and_leave_the_frame() {
    let mut d = Document::new(&NewDocument::default());
    let f = graphic_frame(&mut d);
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let content = Selection { content: true, ..Selection::items(vec![f]) };
    let set_params = |a: &[Action]| match a.last() {
        Some(Action::Preview(cmd, p)) if cmd == "transform.set" => p.clone(),
        other => panic!("{other:?}"),
    };
    for tool in ["selection", "directSelection"] {
        let mut t = create(tool);
        let cx = ctx(&d, &content, &c, &l);
        // The graphic's bottom-right corner, (250, 200), outside the frame's (200, 200).
        let corner = spread_pt(&l, 250.0, 200.0);
        assert_ne!(t.cursor(&cx, corner, Mods::default()), Cursor::Arrow, "{tool}");
        assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, corner.x, corner.y)), vec![Action::Begin("Resize Content".into())], "{tool}");
        let to = spread_pt(&l, 300.0, 250.0);
        let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, to.x, to.y));
        let p = set_params(&a);
        assert_eq!(
            (&p["ids"], &p["content"], &p["bounds"]),
            (&serde_json::json!([f.0]), &serde_json::json!(true), &serde_json::json!([50.0, 100.0, 300.0, 250.0]))
        );
        assert!(t.overlays(&cx).contains(&Overlay::ContentGhost(f)));
        // Shift keeps the graphic's proportions (2:1).
        let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, to.x, to.y).with_mods(Mods { shift: true, ..Default::default() }));
        let b = set_params(&a)["bounds"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
        assert!(((b[2] - b[0]) / (b[3] - b[1]) - 2.0).abs() < 1e-6, "{b:?}");
        assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, to.x, to.y)), vec![Action::Commit]);
    }
    // The frame's own handles don't resize the frame while its graphic is selected.
    let mut t = create("selection");
    let frame_corner = spread_pt(&l, 200.0, 200.0);
    let a = t.pointer(&ctx(&d, &content, &c, &l), &PointerEvent::new(PointerKind::Down, frame_corner.x, frame_corner.y));
    assert!(!a.contains(&Action::Begin("Resize".into())), "{a:?}");
}

#[test]
fn eyedropper_ignores_inactive_states_of_a_multi_state_object() {
    use designcraft_doc::{Asset, AssetId, Content, Graphic};
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    d.assets.insert(
        AssetId(1),
        std::sync::Arc::new(Asset {
            id: AssetId(1),
            name: "photo.png".into(),
            mime: "image/png".into(),
            link: None,
            data: designcraft_doc::AssetData::embedded(vec![]),
            pixels: Some((100, 100)),
            ..Default::default()
        }),
    );
    let area = Rect::new(100.0, 100.0, 200.0, 200.0);
    let raster = {
        let mut it = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(area));
        it.content = Content::Graphic(Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: AssetId(1),
            size: (100.0, 100.0),
            xf: designcraft_geom::Affine::translate((0.0, 0.0)),
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        it
    };
    let mut vector = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(area));
    vector.fill.swatch = "[Black]".into();
    let target = add_rect(&mut d, Rect::new(400.0, 100.0, 450.0, 150.0));
    let s = Selection { items: vec![target], ..Default::default() };
    let samples_image = |a: &[Action]| a.iter().any(|a| matches!(a, Action::Exec(c, _) if c == "color.sample"));
    // Children [vector, raster] with the raster on top: it samples only while it is the active state.
    for (active, samples) in [(1, true), (0, false)] {
        let mut group = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(area));
        group.content = Content::Group { items: vec![std::sync::Arc::new(vector.clone()), std::sync::Arc::new(raster.clone())] };
        group.states = vec!["a".into(), "b".into()];
        group.active_state = active;
        let mut d2 = d.clone();
        d2.insert_item(SpreadRef::Doc(0), group, None).unwrap();
        let (c, l) = (Cache::new(), CanvasLayout::new(&d2, false));
        let off = l.xf(SpreadRef::Doc(0)).translation();
        let cx = ctx(&d2, &s, &c, &l);
        let a = create("eyedropper").pointer(&cx, &PointerEvent::new(PointerKind::Down, 120.0 + off.x, 130.0 + off.y));
        assert_eq!(samples_image(&a), samples, "active state {active}: {a:?}");
    }
}

#[test]
fn loaded_text_cursor_threads_into_a_frame_inside_a_group() {
    // `hit` stops at the group, so the loaded cursor showed NotAllowed over a text frame inside
    // one and a click did nothing. InDesign threads into it (gaps 27).
    let mut td = thread_doc();
    let lid = td.d.default_layer();
    let rect = Rect::new(600.0, 100.0, 700.0, 200.0);
    // The frame, then the same frame moved inside a group. Both transforms are the identity, so
    // the child's coordinates stay the spread's.
    let (inner, _) = td.d.add_text_frame(SpreadRef::Doc(0), rect, lid, "", ParaFormat::default()).unwrap();
    let frame_item = td.d.item(inner).cloned().unwrap();
    td.d.remove_item(inner).unwrap();
    let gid = ItemId(td.d.alloc());
    let mut group = Item::new(gid, lid, Shape::Group, shapes::rectangle(rect));
    group.content = designcraft_doc::item::Content::Group { items: vec![std::sync::Arc::new(frame_item)] };
    td.d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
    td.l = CanvasLayout::new(&td.d, false);

    let mut t = create("selection");
    let cx = td.cx();
    click(&mut t, &cx, td.port(td.a, true), Mods::default());
    let p = td.at(650.0, 150.0);

    // Selection still reaches the group, which is what a plain click there should pick.
    assert_eq!(cx.hit(p).map(|(_, i)| i), Some(gid));
    // The loaded text cursor reaches the frame inside it.
    assert_eq!(cx.hit_text_frame(p).map(|(_, i)| i), Some(inner), "the frame in the group");
    assert_eq!(t.cursor(&cx, p, Mods::default()), Cursor::ThreadLink);
    // And the click threads to that frame, not to the group.
    assert_eq!(click(&mut t, &cx, p, Mods::default()), thread_exec(serde_json::json!({"from": td.a.0, "to": inner.0})));

    // A group with nothing threadable in it still says no.
    let mut td2 = thread_doc();
    let r2 = Rect::new(600.0, 300.0, 700.0, 400.0);
    let plain = ItemId(td2.d.alloc());
    let child = Item::new(plain, lid, Shape::Rectangle, shapes::rectangle(r2));
    let g2 = ItemId(td2.d.alloc());
    let mut group2 = Item::new(g2, lid, Shape::Group, shapes::rectangle(r2));
    group2.content = designcraft_doc::item::Content::Group { items: vec![std::sync::Arc::new(child)] };
    td2.d.insert_item(SpreadRef::Doc(0), group2, None).unwrap();
    td2.l = CanvasLayout::new(&td2.d, false);
    let cx2 = td2.cx();
    let mut t2 = create("selection");
    click(&mut t2, &cx2, td2.port(td2.a, true), Mods::default());
    let q = td2.at(650.0, 350.0);
    assert_eq!(cx2.hit_text_frame(q).map(|(_, i)| i), None, "no text frame in that group");
    assert_eq!(t2.cursor(&cx2, q, Mods::default()), Cursor::NotAllowed);
}

/// A text frame holding a 24 × 40 inline box after "Before": (document, story, the box's canvas rect).
fn inline_box_doc() -> (Document, designcraft_doc::StoryId) {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 400.0, 400.0), lid, "Before after", ParaFormat::default()).unwrap();
    let item = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 24.0, 40.0)));
    let obj = designcraft_doc::AnchoredObject::new(item, designcraft_doc::AnchorPosition::Inline { y_offset: 0.0 });
    d.story_mut(sid).unwrap().insert_object(7, obj);
    (d, sid)
}

#[test]
fn selection_tool_selects_an_inline_object_and_resizes_it_by_a_handle() {
    let (d, sid) = inline_box_doc();
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let pl = crate::anchored::placed(&d, &c, &l, None);
    assert_eq!(pl.len(), 1);
    let r = pl[0].canvas_rect;
    assert!((r.width() - 24.0).abs() < 1e-6 && (r.height() - 40.0).abs() < 1e-6, "{r:?}");
    // A click on it selects it (not the text frame), and a drag doesn't move it.
    let mut t = create("selection");
    let c0 = r.center();
    assert_eq!(
        t.pointer(&cx, &PointerEvent::new(PointerKind::Down, c0.x, c0.y)),
        vec![Action::Exec("anchored.select".into(), serde_json::json!({"story": sid.0, "index": 0}))]
    );
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, c0.x + 30.0, c0.y)).is_empty());
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, c0.x + 30.0, c0.y)).is_empty());
    // Selected, its left handle drags an outline (the object stays as it is while dragging, as in
    // InDesign); on release it resizes in its own space and the text places it again.
    let s = Selection { anchored: Some(designcraft_doc::AnchoredSel { story: sid, index: 0, cell: None }), ..Default::default() };
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("selection");
    let left = Point::new(r.x0, r.center().y);
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, left.x, left.y)), vec![Action::Handled]);
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, left.x + 6.0, left.y)), vec![Action::Handled]);
    let ov = t.overlays(&cx);
    assert!(ov.iter().any(|o| matches!(o, Overlay::Path { path, .. } if (designcraft_geom::Shape::bounding_box(path).x0 - (r.x0 + 6.0)).abs() < 1e-6 && (designcraft_geom::Shape::bounding_box(path).x1 - r.x1).abs() < 1e-6)), "{ov:?}");
    // A new document measures in picas: 18 pt is 1p6.
    assert!(ov.iter().any(|o| matches!(o, Overlay::Measure { text, .. } if text.starts_with("W: 1p6"))), "{ov:?}");
    // The readout is in the document's units (inches here), not the tool's default.
    let mut din = d.clone();
    din.settings.horizontal_units = Unit::Inches;
    din.settings.vertical_units = Unit::Inches;
    let lin = CanvasLayout::new(&din, false);
    let cxin = ctx(&din, &s, &c, &lin);
    let mut t2 = create("selection");
    t2.pointer(&cxin, &PointerEvent::new(PointerKind::Down, left.x, left.y));
    t2.pointer(&cxin, &PointerEvent::new(PointerKind::Drag, left.x + 6.0, left.y));
    let ov = t2.overlays(&cxin);
    assert!(ov.iter().any(|o| matches!(o, Overlay::Measure { text, .. } if text.contains(" in") && !text.contains("pt"))), "{ov:?}");
    match t.pointer(&cx, &PointerEvent::new(PointerKind::Up, left.x + 6.0, left.y)).as_slice() {
        [Action::Exec(cmd, p)] => {
            assert_eq!(cmd, "anchored.resize");
            assert_eq!(p["from"], serde_json::json!([0.0, 0.0, 24.0, 40.0]));
            assert_eq!(p["to"], serde_json::json!([6.0, 0.0, 24.0, 40.0]));
            assert_eq!(p["content"], false);
        }
        other => panic!("{other:?}"),
    }
    // A press on a handle without a drag changes nothing.
    let mut t = create("selection");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, r.x1, r.y1));
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, r.x1, r.y1)).is_empty());
    // Clicking the text beside it selects the frame as before.
    let mut t = create("selection");
    let a = t.pointer(
        &cx,
        &PointerEvent::new(PointerKind::Down, 380.0 + l.xf(SpreadRef::Doc(0)).translation().x, 380.0 + l.xf(SpreadRef::Doc(0)).translation().y),
    );
    assert!(matches!(a.as_slice(), [Action::Exec(c, _)] if c == "selection.set"), "{a:?}");
}

/// Review of #1195: an item stacked above an anchored object's text frame keeps a click on it;
/// the object is only picked where its own frame is the top item.
#[test]
fn an_item_above_the_text_frame_keeps_a_click_on_an_anchored_object() {
    let (mut d, _) = inline_box_doc();
    let c = Cache::new();
    let r = crate::anchored::placed(&d, &c, &CanvasLayout::new(&d, false), None)[0].canvas_rect;
    let (s, l) = (Selection::default(), CanvasLayout::new(&d, false));
    let p = r.center();
    let mut t = create("selection");
    let a = t.pointer(&ctx(&d, &s, &c, &l), &PointerEvent::new(PointerKind::Down, p.x, p.y));
    assert!(matches!(a.as_slice(), [Action::Exec(c, _)] if c == "anchored.select"), "{a:?}");
    // A filled rectangle over the object, above the text frame.
    let lid = d.default_layer();
    let spread = l.xf(SpreadRef::Doc(0)).inverse() * p;
    let box_id = ItemId(d.alloc());
    let mut cover =
        Item::new(box_id, lid, Shape::Rectangle, shapes::rectangle(Rect::new(spread.x - 30.0, spread.y - 30.0, spread.x + 30.0, spread.y + 30.0)));
    cover.fill = designcraft_doc::Fill::swatch("Black");
    d.insert_item(SpreadRef::Doc(0), cover, None).unwrap();
    let l = CanvasLayout::new(&d, false);
    let mut t = create("selection");
    let a = t.pointer(&ctx(&d, &s, &c, &l), &PointerEvent::new(PointerKind::Down, p.x, p.y));
    assert!(!a.iter().any(|a| matches!(a, Action::Exec(c, _) if c == "anchored.select")), "the item above wins: {a:?}");
    assert!(a.iter().any(|a| matches!(a, Action::Exec(c, p) if c == "selection.set" && p["ids"] == serde_json::json!([box_id.0]))), "{a:?}");
}

/// Review of #1195: a selected anchored object takes Delete and Backspace (`edit.clear`) and
/// Escape (deselect) from the Selection tool; the arrows don't move it (it flows with the text).
#[test]
fn keys_act_on_a_selected_anchored_object() {
    let (d, sid) = inline_box_doc();
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let s = Selection { anchored: Some(designcraft_doc::AnchoredSel { story: sid, index: 0, cell: None }), ..Default::default() };
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("selection");
    for key in [ToolKey::Delete, ToolKey::Backspace] {
        assert_eq!(t.key(&cx, key, Mods::default()), vec![Action::Exec("edit.clear".into(), serde_json::json!({}))], "{key:?}");
    }
    assert_eq!(t.key(&cx, ToolKey::Escape, Mods::default()), vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": []}))]);
    assert!(t.key(&cx, ToolKey::Left, Mods::default()).is_empty());
}

/// Review of #1195: the Selection tool doesn't pick an anchored object it can't select: one in a
/// locked text frame (`anchored.select` refuses it), or a hidden one (it isn't drawn).
#[test]
fn locked_frames_and_hidden_anchored_objects_are_not_picked() {
    let (d, sid) = inline_box_doc();
    let c = Cache::new();
    let r = crate::anchored::placed(&d, &c, &CanvasLayout::new(&d, false), None)[0].canvas_rect;
    let mut locked = d.clone();
    let frame = locked.story(sid).unwrap().frames[0];
    locked.item_mut(frame).unwrap().locked = true;
    let mut hidden = d.clone();
    std::sync::Arc::make_mut(&mut hidden.story_mut(sid).unwrap().objects[0]).item.hidden = true;
    for (what, d) in [("locked frame", &locked), ("hidden object", &hidden)] {
        let l = CanvasLayout::new(d, false);
        assert!(crate::anchored::placed(d, &c, &l, None).is_empty(), "{what}");
        assert!(crate::anchored::at(d, &c, &l, r.center()).is_none(), "{what}");
    }
}

/// Review of #1195: Shift on a selected anchored object's handle resizes it proportionally, as
/// other frames; a Shift-click on an unselected one doesn't select it.
#[test]
fn shift_on_an_anchored_handle_resizes_proportionally() {
    let (d, sid) = inline_box_doc();
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let r = crate::anchored::placed(&d, &c, &l, None)[0].canvas_rect;
    let shift = Mods { shift: true, ..Default::default() };
    let s = Selection { anchored: Some(designcraft_doc::AnchoredSel { story: sid, index: 0, cell: None }), ..Default::default() };
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("selection");
    // The bottom-right corner, dragged 12 to the right with Shift: 24 × 40 becomes 36 × 60.
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, r.x1, r.y1).with_mods(shift)), vec![Action::Handled]);
    t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, r.x1 + 12.0, r.y1).with_mods(shift));
    match t.pointer(&cx, &PointerEvent::new(PointerKind::Up, r.x1 + 12.0, r.y1).with_mods(shift)).as_slice() {
        [Action::Exec(cmd, p)] => {
            assert_eq!(cmd, "anchored.resize");
            let to: Vec<f64> = serde_json::from_value(p["to"].clone()).unwrap();
            assert!(((to[2] - to[0]) / (to[3] - to[1]) - 24.0 / 40.0).abs() < 1e-6, "proportional: {to:?}");
        }
        other => panic!("{other:?}"),
    }
    // Unselected, a Shift-click on it doesn't select it on its own.
    let none = Selection::default();
    let cx = ctx(&d, &none, &c, &l);
    let mut t = create("selection");
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, r.center().x, r.center().y).with_mods(shift));
    assert!(!a.iter().any(|a| matches!(a, Action::Exec(c, _) if c == "anchored.select")), "{a:?}");
}

#[test]
fn parent_resize_page_tool_targets_the_visible_parent() {
    let d = Document::new(&NewDocument { width: 400.0, height: 600.0, pages: 3, facing_pages: true, ..Default::default() });
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, true));
    let cx = ctx(&d, &s, &c, &l);
    let p = l.to_canvas(SpreadRef::Parent(0), d.parents[0].pages[0].bounds().center());
    let mut t = create("page");
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::DoubleClick, p.x, p.y));
    assert_eq!(
        a,
        vec![Action::Dialog(
            "cmd:layout.parentPageSize".into(),
            serde_json::json!({"parent": d.parents[0].id.0, "page": 0, "width": 400.0, "height": 600.0})
        )],
        "double click must target the visible parent instead of document page zero"
    );
}

#[test]
fn parent_resize_selection_tracks_ids_and_never_crosses_canvas_modes() {
    let mut d = Document::new(&NewDocument::default());
    let second = d.add_parent("B", "Parent", 1, 12.0, designcraft_doc::Margins::uniform(36.0));
    let selection = Selection { page: Some(0), parent_page: Some((second, 1)), ..Default::default() };
    let l = CanvasLayout::new(&d, true);
    assert_eq!(l.selected_page(&d, &selection), Some((SpreadRef::Parent(1), 1)));
    d.parents.swap(0, 1);
    let l = CanvasLayout::new(&d, true);
    assert_eq!(l.selected_page(&d, &selection), Some((SpreadRef::Parent(0), 1)));
    assert_eq!(CanvasLayout::new(&d, false).selected_page(&d, &selection), Some((SpreadRef::Doc(0), 0)));
    d.parents.remove(0);
    assert_eq!(CanvasLayout::new(&d, true).selected_page(&d, &selection), None);
    let selection = Selection { page: Some(0), ..Default::default() };
    assert_eq!(CanvasLayout::new(&d, true).selected_page(&d, &selection), None);
}

#[test]
fn direct_selection_click_on_one_of_several_selected_frames_selects_only_it() {
    let mut d = Document::new(&NewDocument::default());
    let a = add_rect(&mut d, Rect::new(100.0, 100.0, 200.0, 200.0));
    let b = add_rect(&mut d, Rect::new(300.0, 100.0, 400.0, 200.0));
    let (s, c, l) = (Selection::items(vec![a, b]), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let p = spread_pt(&l, 150.0, 150.0);
    let mut t = create("directSelection");
    let acts = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p.x, p.y));
    assert_eq!(acts, vec![Action::Exec("selection.set".into(), serde_json::json!({"ids": [a.0], "content": true}))]);
}

#[test]
fn pulling_a_corner_of_an_unselected_frame_selects_the_frame_not_its_content() {
    let mut d = Document::new(&NewDocument::default());
    let a = add_rect(&mut d, Rect::new(100.0, 100.0, 200.0, 200.0));
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let p = spread_pt(&l, 200.0, 100.0);
    let mut t = create("directSelection");
    let acts = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p.x, p.y));
    assert_eq!(
        acts,
        vec![
            Action::Exec("selection.set".into(), serde_json::json!({"ids": [a.0], "content": false, "anchors": [[a.0, 0, 1]]})),
            Action::Begin("Move Anchor".into())
        ]
    );
}

#[test]
fn anchor_drag_on_a_rotated_spread_sends_a_spread_space_delta() {
    let mut d = Document::new(&NewDocument::default());
    let a = add_rect(&mut d, Rect::new(100.0, 100.0, 200.0, 200.0));
    Arc::make_mut(&mut d.spreads[0]).pages[0].view_rotation = 1;
    let (s, c, l) = (Selection::items(vec![a]), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let p = l.to_canvas(SpreadRef::Doc(0), Point::new(200.0, 100.0));
    let mut t = create("directSelection");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p.x, p.y));
    let acts = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p.x + 50.0, p.y));
    let [Action::Preview(cmd, params)] = acts.as_slice() else { panic!("{acts:?}") };
    assert_eq!(cmd, "path.moveAnchors");
    let want = l.delta_to_spread(SpreadRef::Doc(0), Vec2::new(50.0, 0.0));
    assert!(want.y.abs() > 1.0, "the view rotation turns a canvas x move into a spread y move: {want:?}");
    let (dx, dy) = (params["dx"].as_f64().unwrap(), params["dy"].as_f64().unwrap());
    assert!((dx - want.x).abs() < 1e-6 && (dy - want.y).abs() < 1e-6, "{params} want {want:?}");
}

/// Direct Selection selects anchor points with a marquee across several frames, and dragging one of
/// them moves them all, as InDesign does when the top points of a row of frames are dragged to slant
/// them (Zero2Graphic's page layout tutorial, 1:15).
#[test]
fn direct_selection_marquee_selects_points_of_several_frames_and_drags_them_together() {
    let mut d = Document::new(&NewDocument::default());
    let a = add_rect(&mut d, Rect::new(100.0, 100.0, 200.0, 200.0));
    let b = add_rect(&mut d, Rect::new(200.0, 100.0, 300.0, 200.0));
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let none = Selection::default();
    let mut t = create("directSelection");
    // A marquee around the top edges: the four top points, not the frames' bottom ones.
    let (p0, p1) = (spread_pt(&l, 80.0, 90.0), spread_pt(&l, 320.0, 110.0));
    t.pointer(&ctx(&d, &none, &c, &l), &PointerEvent::new(PointerKind::Down, p0.x, p0.y));
    t.pointer(&ctx(&d, &none, &c, &l), &PointerEvent::new(PointerKind::Drag, p1.x, p1.y));
    let up = t.pointer(&ctx(&d, &none, &c, &l), &PointerEvent::new(PointerKind::Up, p1.x, p1.y));
    let Some(Action::Exec(cmd, p)) = up.last() else { panic!("{up:?}") };
    assert_eq!(cmd, "selection.set");
    assert_eq!(p["ids"], serde_json::json!([a.0, b.0]));
    let mut got: Vec<(u64, u64, u64)> =
        p["anchors"].as_array().unwrap().iter().map(|v| (v[0].as_u64().unwrap(), v[1].as_u64().unwrap(), v[2].as_u64().unwrap())).collect();
    got.sort();
    assert_eq!(got, vec![(a.0, 0, 0), (a.0, 0, 1), (b.0, 0, 0), (b.0, 0, 1)]);
    // With another frame selected before, a marquee without Shift selects only the paths whose
    // points it takes; with Shift the other frame stays selected.
    let other = add_rect(&mut d, Rect::new(400.0, 400.0, 450.0, 450.0));
    let l = CanvasLayout::new(&d, false);
    let was = Selection { items: vec![other], ..Default::default() };
    let shift = Mods { shift: true, ..Default::default() };
    for (mods, want) in [(Mods::default(), serde_json::json!([a.0, b.0])), (shift, serde_json::json!([other.0, a.0, b.0]))] {
        t.pointer(&ctx(&d, &was, &c, &l), &PointerEvent::new(PointerKind::Down, p0.x, p0.y).with_mods(mods));
        t.pointer(&ctx(&d, &was, &c, &l), &PointerEvent::new(PointerKind::Drag, p1.x, p1.y).with_mods(mods));
        let up = t.pointer(&ctx(&d, &was, &c, &l), &PointerEvent::new(PointerKind::Up, p1.x, p1.y).with_mods(mods));
        let Some(Action::Exec(_, p)) = up.last() else { panic!("{up:?}") };
        assert_eq!(p["ids"], want, "{mods:?}");
    }
    // Those points selected: dragging one moves all four, in one preview.
    let sel = Selection { items: vec![a, b], anchors: vec![(a, 0, 0), (a, 0, 1), (b, 0, 0), (b, 0, 1)], ..Default::default() };
    let cx = ctx(&d, &sel, &c, &l);
    let at = spread_pt(&l, 200.0, 100.0);
    let down = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, at.x, at.y));
    assert_eq!(down, vec![Action::Begin("Move Anchors".into())]);
    let drag = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, at.x + 36.0, at.y + 3.0).with_mods(shift));
    let Some(Action::Preview(cmd, p)) = drag.last() else { panic!("{drag:?}") };
    assert_eq!(cmd, "path.moveAnchors");
    assert_eq!(p["points"].as_array().map(Vec::len), Some(4), "{p}");
    // Shift keeps the move horizontal.
    // Each point carries its own movement (in its spread): here all the same.
    let moves = |p: &serde_json::Value| -> Vec<(f64, f64)> {
        p["points"].as_array().unwrap().iter().map(|v| (v[3].as_f64().unwrap(), v[4].as_f64().unwrap())).collect()
    };
    assert!(moves(p).iter().all(|&(x, y)| (x - 36.0).abs() < 1e-9 && y.abs() < 1e-9), "{p}");
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, at.x + 36.0, at.y)), vec![Action::Commit]);
    // A Shift-drag that starts on a selected point keeps it: all four move, constrained.
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, at.x, at.y).with_mods(shift));
    let drag = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, at.x + 3.0, at.y + 30.0).with_mods(shift));
    let Some(Action::Preview(_, p)) = drag.last() else { panic!("{drag:?}") };
    assert_eq!(p["points"].as_array().map(Vec::len), Some(4), "{p}");
    assert!(moves(p).iter().all(|&(x, y)| x.abs() < 1e-9 && (y - 30.0).abs() < 1e-9), "vertical: {p}");
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, at.x, at.y + 30.0).with_mods(shift)), vec![Action::Commit]);
    // Shift+click on a selected point takes it out of the selection, on release; the arrow keys
    // move the points.
    let out = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, at.x, at.y).with_mods(shift));
    assert!(!out.iter().any(|a| matches!(a, Action::Exec(..))), "kept while it may become a drag: {out:?}");
    // A jiggle inside the drag tolerance moves nothing: it is still a click.
    let jiggle = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, at.x + 1.0, at.y + 1.0).with_mods(shift));
    assert!(jiggle.is_empty(), "{jiggle:?}");
    let out = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, at.x + 1.0, at.y + 1.0).with_mods(shift));
    let Some(Action::Exec(cmd, p)) = out.last() else { panic!("{out:?}") };
    assert_eq!(cmd, "selection.set");
    assert_eq!(p["anchors"].as_array().map(Vec::len), Some(3), "{p}");
    let keys = t.key(&cx, ToolKey::Right, Mods::default());
    assert!(
        matches!(keys.as_slice(), [Action::Exec(cmd, p)] if cmd == "path.moveAnchors" && p["points"].as_array().map(Vec::len) == Some(4)),
        "{keys:?}"
    );
    // Delete deletes the selected points, not their paths.
    assert_eq!(t.key(&cx, ToolKey::Delete, Mods::default()), vec![Action::Exec("path.deletePoints".into(), serde_json::json!({}))]);
    // On a spread turned a quarter on screen, → moves the points right on screen: up or down in
    // the spread, not across it.
    let mut turned = d.clone();
    std::sync::Arc::make_mut(&mut turned.spreads[0]).pages[0].view_rotation = 1;
    let lt = CanvasLayout::new(&turned, false);
    let cxt = ctx(&turned, &sel, &c, &lt);
    let keys = t.key(&cxt, ToolKey::Right, Mods::default());
    let [Action::Exec(_, p)] = keys.as_slice() else { panic!("{keys:?}") };
    let inc = turned.settings.keyboard_increment;
    let want = lt.delta_to_spread(SpreadRef::Doc(0), designcraft_geom::Vec2::new(inc, 0.0));
    assert!(want.x.abs() < 1e-9 && (want.y.abs() - inc).abs() < 1e-9, "a quarter turn: {want:?}");
    assert!(moves(p).iter().all(|&(x, y)| (x - want.x).abs() < 1e-9 && (y - want.y).abs() < 1e-9), "{p}");
}

#[test]
fn gap_tool_follows_snapping_settings() {
    let mut d = Document::new(&NewDocument::default());
    add_rect(&mut d, Rect::new(100.0, 100.0, 180.0, 200.0));
    add_rect(&mut d, Rect::new(200.0, 100.0, 300.0, 200.0));
    add_rect(&mut d, Rect::new(250.0, 250.0, 320.0, 350.0));
    Arc::make_mut(&mut d.spreads[0]).pages[0].guides.push(Guide {
        orientation: Orientation::Vertical,
        position: 225.0,
        spread: false,
        locked: false,
        layer: None,
        liquid: false,
    });
    Arc::make_mut(&mut d.spreads[0]).pages[0].guides.push(Guide {
        orientation: Orientation::Vertical,
        position: 310.0,
        spread: false,
        locked: false,
        layer: None,
        liquid: false,
    });
    let sel = Selection::default();
    let c = Cache::new();
    let l = CanvasLayout::new(&d, false);
    let p0 = spread_pt(&l, 190.0, 150.0);

    let drag_dx = |snap: SnapView, mods: Mods, raw_dx: f64| -> (f64, Vec<Overlay>) {
        let mut t = create("gap");
        let cx = ToolContext { snap, ..ctx(&d, &sel, &c, &l) };
        t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p0.x, p0.y));
        let drag = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p0.x + raw_dx, p0.y).with_mods(mods));
        let Some(Action::Preview(cmd, p)) = drag.last() else { panic!("{drag:?}") };
        assert_eq!(cmd, "gap.move");
        let overlays = t.overlays(&cx);
        t.pointer(&cx, &PointerEvent::new(PointerKind::Up, p0.x + raw_dx, p0.y).with_mods(mods));
        (p["dx"].as_f64().unwrap(), overlays)
    };

    // Ruler guide at x = 225: gap right edge is 200 + 23 = 223, snaps +2 pt to 225.
    let (dx, _) = drag_dx(SnapView::FACTORY, Mods::default(), 23.0);
    assert!((dx - 25.0).abs() < 1e-6, "expected snap to guide (dx=25), got {dx}");

    // Snapping off: stays at raw 23.0.
    let (dx, overlays) = drag_dx(SnapView::OFF, Mods::default(), 23.0);
    assert!((dx - 23.0).abs() < 1e-6, "expected unsnapped dx=23, got {dx}");
    assert!(overlays.is_empty(), "expected no overlays when snap is off: {overlays:?}");

    // Cmd suspends snapping: stays at raw 23.0.
    let (dx, overlays) = drag_dx(SnapView::FACTORY, Mods { cmd: true, ..Default::default() }, 23.0);
    assert!((dx - 23.0).abs() < 1e-6, "expected unsnapped dx=23 with Cmd, got {dx}");
    assert!(overlays.is_empty(), "expected no overlays with Cmd: {overlays:?}");

    // Smart guide alignment to third item's left edge (x = 250): gap left edge 180 + 68 = 248, snaps to 250 (dx = 70).
    let (dx, overlays) = drag_dx(SnapView::FACTORY, Mods::default(), 68.0);
    assert!((dx - 70.0).abs() < 1e-6, "expected smart-guide snap (dx=70), got {dx}");
    assert!(overlays.iter().any(|o| matches!(o, Overlay::Guide { .. })), "expected alignment guide overlay: {overlays:?}");

    // Smart guides disabled: no snap to third item.
    let no_smart = SnapView { smart_guides: false, ..SnapView::FACTORY };
    let (dx, overlays) = drag_dx(no_smart, Mods::default(), 68.0);
    assert!((dx - 68.0).abs() < 1e-6, "expected no smart-guide snap when disabled, got {dx}");
    assert!(overlays.is_empty(), "expected no guide overlay when smart_guides=false: {overlays:?}");

    // Ruler guide beyond gap_move's minimum-width clamp (right item [200..300] clamps at x=299, max_delta=99):
    // dragging 108 pt reaches x=308 near guide x=310 (dx=110), which must be rejected as unreachable.
    let (dx, overlays) = drag_dx(no_smart, Mods::default(), 108.0);
    assert!((dx - 108.0).abs() < 1e-6, "expected unreachable snap target to be rejected, got {dx}");
    assert!(overlays.is_empty(), "expected no guide overlay for unreachable snap target: {overlays:?}");

    // With two left neighbours of different widths ([100..180] and [140..180]), dragging left by 60 pt
    // without a snap match preserves the raw delta (-60) instead of clamping it to the narrower item (-39).
    let mut d2 = Document::new(&NewDocument::default());
    add_rect(&mut d2, Rect::new(100.0, 100.0, 180.0, 150.0));
    add_rect(&mut d2, Rect::new(140.0, 150.0, 180.0, 200.0));
    add_rect(&mut d2, Rect::new(200.0, 100.0, 300.0, 200.0));
    let l2 = CanvasLayout::new(&d2, false);
    let q0 = spread_pt(&l2, 190.0, 150.0);
    let mut t2 = create("gap");
    let cx2 = ToolContext { snap: SnapView::FACTORY, ..ctx(&d2, &sel, &c, &l2) };
    t2.pointer(&cx2, &PointerEvent::new(PointerKind::Down, q0.x, q0.y));
    let drag2 = t2.pointer(&cx2, &PointerEvent::new(PointerKind::Drag, q0.x - 60.0, q0.y));
    let Some(Action::Preview(cmd2, p2)) = drag2.last() else { panic!("{drag2:?}") };
    assert_eq!(cmd2, "gap.move");
    assert!((p2["dx"].as_f64().unwrap() - (-60.0)).abs() < 1e-6, "expected raw dx=-60 preserved, got {p2}");
    assert!(t2.overlays(&cx2).is_empty(), "expected no guide overlay without snap match");
    t2.pointer(&cx2, &PointerEvent::new(PointerKind::Up, q0.x - 60.0, q0.y));
}

/// While the place cursor drags out a grid, the arrow keys change it and are handled, even at a
/// limit, so the session doesn't try them elsewhere; other keys and keys before a drag aren't.
#[test]
fn place_gun_grid_arrow_keys_are_handled_during_a_drag() {
    let d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let mut t = create("placeGun");
    assert!(t.key(&cx, ToolKey::Right, Mods::default()).is_empty(), "no drag yet");
    let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 10.0, 10.0));
    let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 110.0, 60.0));
    for key in [ToolKey::Right, ToolKey::Up, ToolKey::Left, ToolKey::Left, ToolKey::Down, ToolKey::Down] {
        assert_eq!(t.key(&cx, key, Mods::default()), vec![Action::Handled], "{key:?}");
    }
    assert!(t.key(&cx, ToolKey::Delete, Mods::default()).is_empty());
}

/// Escape drops only the current loaded image; between drags the arrows cycle the loaded images,
/// and during a drag they keep their grid meaning.
#[test]
fn place_gun_escape_skips_and_arrows_cycle_between_drags() {
    let d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let mut cx = ctx(&d, &s, &c, &l);
    cx.loaded = Some((40.0, 20.0));
    let mut t = create("placeGun");
    let exec = |cmd: &str, p: serde_json::Value| vec![Action::Exec(cmd.into(), p)];
    assert_eq!(t.key(&cx, ToolKey::Escape, Mods::default()), exec("place.skip", serde_json::json!({})));
    for (key, dir) in [(ToolKey::Right, 1), (ToolKey::Down, 1), (ToolKey::Left, -1), (ToolKey::Up, -1)] {
        assert_eq!(t.key(&cx, key, Mods::default()), exec("place.cycle", serde_json::json!({"dir": dir})), "{key:?}");
    }
    let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 10.0, 10.0));
    let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 110.0, 60.0));
    assert_eq!(t.key(&cx, ToolKey::Right, Mods::default()), vec![Action::Handled]);
    // Nothing loaded: Escape leaves the tool instead of asking to skip an image there isn't.
    cx.loaded = None;
    assert_eq!(t.key(&cx, ToolKey::Escape, Mods::default()), vec![Action::SwitchTool("selection".into())]);
}

/// A place-cursor grid drag too thin for its cells shows and places the single frame an ordinary
/// drag would; one with room shows its cells and places the grid.
#[test]
fn place_gun_grid_too_small_for_its_cells_previews_and_places_one_frame() {
    let d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let mut cx = ctx(&d, &s, &c, &l);
    cx.loaded = Some((40.0, 20.0));
    // Drag from (10, 10) to `to`, pressing ↑ (two rows) when `grid`: the overlay before release,
    // and the release.
    let drag = |to: (f64, f64), grid: bool| {
        let mut t = create("placeGun");
        let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 10.0, 10.0));
        let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, to.0, to.1));
        if grid {
            assert_eq!(t.key(&cx, ToolKey::Up, Mods::default()), vec![Action::Handled]);
        }
        let shown = t.overlays(&cx);
        (shown, t.pointer(&cx, &PointerEvent::new(PointerKind::Up, to.0, to.1)))
    };
    // 100 × 8 pt: two rows 6 pt apart leave each a 1 pt cell; 100 × 4 pt leaves none.
    let (shown, out) = drag((110.0, 18.0), true);
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert!(matches!(out.as_slice(), [Action::Exec(cmd, p)] if cmd == "place.grid" && p["rows"] == 2), "{out:?}");
    let (shown, out) = drag((110.0, 14.0), true);
    let (single_shown, single_out) = drag((110.0, 14.0), false);
    assert_eq!(shown, single_shown);
    assert_eq!(out, single_out);
    assert!(matches!(out.as_slice(), [Action::Exec(cmd, _)] if cmd == "place.drop"), "{out:?}");
}

/// On a rotated spread a place-cursor grid previews the cells it places: worked out on the spread,
/// then shown on the canvas, so two columns on the spread don't preview as two across the canvas.
#[test]
fn place_gun_grid_preview_matches_the_release_on_a_rotated_spread() {
    let mut d = Document::new(&NewDocument::default());
    std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].view_rotation = 1;
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let (start, end) = (Point::new(10.0, 10.0), Point::new(210.0, 110.0));
    let (spread, a) = l.spread_at(start).unwrap();
    let b = l.to_spread(spread, end);
    let mut t = create("placeGun");
    let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, start.x, start.y));
    let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, end.x, end.y));
    assert_eq!(t.key(&cx, ToolKey::Right, Mods::default()), vec![Action::Handled]);
    let shown = t.overlays(&cx);
    let out = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, end.x, end.y));
    assert!(matches!(out.as_slice(), [Action::Exec(cmd, p)] if cmd == "place.grid" && p["columns"] == 2 && p["gutter"] == 6.0), "{out:?}");
    // Two columns on the spread, 6 pt apart, each shown where its corners land on the canvas.
    let r = Rect::from_points(a, b);
    let w = (r.width() - 6.0) / 2.0;
    let expected: Vec<Overlay> = [r.x0, r.x0 + w + 6.0]
        .into_iter()
        .map(|x| Overlay::Marquee(Rect::from_points(l.to_canvas(spread, Point::new(x, r.y0)), l.to_canvas(spread, Point::new(x + w, r.y1)))))
        .collect();
    assert_eq!(shown.len(), 2, "{shown:?}");
    for (got, want) in shown.iter().zip(&expected) {
        let (Overlay::Marquee(got), Overlay::Marquee(want)) = (got, want) else { panic!("{got:?}") };
        for (g, w) in [(got.x0, want.x0), (got.y0, want.y0), (got.x1, want.x1), (got.y1, want.y1)] {
            assert!((g - w).abs() < 1e-6, "{shown:?} against {expected:?}");
        }
    }
    // A quarter turn: the columns stack down the canvas.
    let (Overlay::Marquee(first), Overlay::Marquee(second)) = (&shown[0], &shown[1]) else { panic!("{shown:?}") };
    assert!((first.x0 - second.x0).abs() < 1e-6, "{shown:?}");
}

/// Holding Cmd (macOS) or Ctrl (Windows/Linux) with the arrow keys during a place-cursor drag
/// adjusts column and row gutters independently, updates the preview to match release, clamps at
/// zero, and resets to the default gutter on the next drag.
#[test]
fn place_gun_grid_cmd_and_ctrl_arrows_adjust_column_and_row_gutters() {
    let d = Document::new(&NewDocument::default());
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let cmd = Mods { cmd: true, ..Default::default() };
    let ctrl = Mods { ctrl: true, ..Default::default() };
    let ctrl_shift = Mods { ctrl: true, shift: true, ..Default::default() };

    let mut t = create("placeGun");
    let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 10.0, 10.0));
    let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 210.0, 210.0));
    assert_eq!(t.key(&cx, ToolKey::Right, Mods::default()), vec![Action::Handled]);
    assert_eq!(t.key(&cx, ToolKey::Up, Mods::default()), vec![Action::Handled]);

    let marquee_rects = |ov: Vec<Overlay>| -> Vec<Rect> {
        ov.into_iter()
            .filter_map(|o| match o {
                Overlay::Marquee(r) => Some(r),
                _ => None,
            })
            .collect()
    };
    let initial = marquee_rects(t.overlays(&cx));
    assert_eq!(initial.len(), 4);
    let initial_col_gap = initial[1].x0 - initial[0].x1;
    let initial_row_gap = initial[2].y0 - initial[0].y1;

    // Cmd+Right widens column gap; Ctrl+Shift+Up widens row gap more; neither changes cell counts.
    assert_eq!(t.key(&cx, ToolKey::Right, cmd), vec![Action::Handled]);
    assert_eq!(t.key(&cx, ToolKey::Right, cmd), vec![Action::Handled]);
    assert_eq!(t.key(&cx, ToolKey::Up, ctrl_shift), vec![Action::Handled]);
    let widened = marquee_rects(t.overlays(&cx));
    assert_eq!(widened.len(), 4);
    let wider_col_gap = widened[1].x0 - widened[0].x1;
    let wider_row_gap = widened[2].y0 - widened[0].y1;
    assert!(wider_col_gap > initial_col_gap, "Cmd+Right widens column gap ({wider_col_gap} vs {initial_col_gap})");
    assert!(
        wider_row_gap > initial_row_gap && wider_row_gap > wider_col_gap,
        "Ctrl+Shift+Up widens row gap further ({wider_row_gap} vs {initial_row_gap}, {wider_col_gap})"
    );

    // Pressing Ctrl+Down past zero clamps the row gap at 0 without going negative.
    for _ in 0..3 {
        assert_eq!(t.key(&cx, ToolKey::Down, ctrl_shift), vec![Action::Handled]);
    }
    let zero_row = marquee_rects(t.overlays(&cx));
    assert_eq!(zero_row.len(), 4);
    assert!((zero_row[2].y0 - zero_row[0].y1).abs() < 1e-6, "row gap clamps at 0");
    assert!((zero_row[1].x0 - zero_row[0].x1 - wider_col_gap).abs() < 1e-6, "column gap stays intact");

    // Release emits columnGutter and rowGutter matching the previewed gaps.
    let out = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 210.0, 210.0));
    let [Action::Exec(cmd_id, p)] = out.as_slice() else { panic!("{out:?}") };
    assert_eq!(cmd_id, "place.grid");
    assert_eq!(p["columns"], 2);
    assert_eq!(p["rows"], 2);
    assert!((p["columnGutter"].as_f64().unwrap() - wider_col_gap).abs() < 1e-6, "{p}");
    assert_eq!(p["rowGutter"].as_f64(), Some(0.0), "{p}");

    // A second drag resets both gutters back to the default, and Ctrl+Left narrows from there.
    let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, 10.0, 10.0));
    let _ = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 210.0, 210.0));
    assert_eq!(t.key(&cx, ToolKey::Right, Mods::default()), vec![Action::Handled]);
    assert_eq!(t.key(&cx, ToolKey::Left, ctrl), vec![Action::Handled]);
    let reset_then_narrow = marquee_rects(t.overlays(&cx));
    let narrowed_col_gap = reset_then_narrow[1].x0 - reset_then_narrow[0].x1;
    assert!(narrowed_col_gap < initial_col_gap && narrowed_col_gap >= 0.0, "{narrowed_col_gap} vs {initial_col_gap}");
    let out = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, 210.0, 210.0));
    assert!(
        matches!(out.as_slice(), [Action::Exec(id, p)] if id == "place.grid" && p["columnGutter"].as_f64().unwrap() < p["rowGutter"].as_f64().unwrap()),
        "{out:?}"
    );
}

/// A turned object's handles sit on its own (turned) box, not on the bounding box around it; a
/// drag on one resizes it along its own axes (`transform.resize` with `own`).
#[test]
fn a_turned_objects_handles_turn_with_it() {
    let mut d = Document::new(&NewDocument::default());
    let id = add_rect(&mut d, Rect::new(100.0, 100.0, 200.0, 150.0));
    let turn = designcraft_geom::Affine::translate((150.0, 125.0))
        * designcraft_geom::Affine::rotate(30f64.to_radians())
        * designcraft_geom::Affine::translate((-150.0, -125.0));
    d.item_mut(id).unwrap().xf = turn;
    let s = Selection { items: vec![id], ..Default::default() };
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let m = l.xf(SpreadRef::Doc(0)) * turn;
    // The corner of the bounding box around the turned rect is no handle.
    let bbox = m.transform_rect_bbox(Rect::new(100.0, 100.0, 200.0, 150.0));
    let mut t = create("selection");
    let down = t.pointer(&cx, &PointerEvent::new(PointerKind::Down, bbox.x1, bbox.y1));
    assert_ne!(down, vec![Action::Begin("Resize".into())]);
    // The turned bottom right corner is.
    let mut t = create("selection");
    let br = m * Point::new(200.0, 150.0);
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, br.x, br.y)), vec![Action::Begin("Resize".into())]);
    // Turned 30°, the right side handle points down-right on the canvas, and so does its cursor;
    // upright it would be the across one.
    let right = m * Point::new(200.0, 125.0);
    assert_eq!(create("selection").cursor(&cx, right, Mods::default()), Cursor::ResizeNwSe);
    // Dragged 50 pt further along its own x axis: 50 pt wider, the same height.
    let to = m * Point::new(250.0, 150.0);
    match &t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, to.x, to.y))[0] {
        Action::Preview(cmd, p) => {
            assert_eq!(cmd, "transform.resize");
            assert_eq!(p["own"], true);
            assert_eq!(p["ids"], serde_json::json!([id.0]));
            let r: Vec<f64> = p["to"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
            let want = [100.0, 100.0, 250.0, 150.0];
            assert!(r.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{r:?}");
        }
        other => panic!("{other:?}"),
    }
}

/// With its content selected a turned object shows the upright box, so its handles are there too.
#[test]
fn a_turned_objects_content_selection_keeps_the_upright_handles() {
    let mut d = Document::new(&NewDocument::default());
    let id = add_rect(&mut d, Rect::new(100.0, 100.0, 200.0, 150.0));
    let turn = designcraft_geom::Affine::translate((150.0, 125.0))
        * designcraft_geom::Affine::rotate(30f64.to_radians())
        * designcraft_geom::Affine::translate((-150.0, -125.0));
    d.item_mut(id).unwrap().xf = turn;
    let s = Selection { items: vec![id], content: true, ..Default::default() };
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let m = l.xf(SpreadRef::Doc(0)) * turn;
    let bbox = m.transform_rect_bbox(Rect::new(100.0, 100.0, 200.0, 150.0));
    let mut t = create("selection");
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, bbox.x1, bbox.y1)), vec![Action::Begin("Resize".into())]);
}

#[test]
fn rotation_tools_keep_the_same_pivot_for_rotated_uneven_shapes() {
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let id = ItemId(doc.alloc());
    let tri = designcraft_geom::PathData::single(designcraft_geom::SubPath::polyline(
        &[Point::new(100.0, 100.0), Point::new(200.0, 100.0), Point::new(100.0, 200.0)],
        true,
    ));
    let mut item = Item::new(id, layer, Shape::Path, tri);
    let spread_center = Point::new(150.0, 150.0);
    item.xf = designcraft_geom::Affine::rotate_about(45f64.to_radians(), spread_center);
    doc.insert_item(SpreadRef::Doc(0), item, None).unwrap();

    let sel = Selection::items(vec![id]);
    let cache = Cache::new();
    let layout = CanvasLayout::new(&doc, false);
    let cx = dims_ctx(&doc, &sel, &cache, &layout, false);
    let want = layout.to_canvas(SpreadRef::Doc(0), spread_center);
    let aabb_center = cx.selection_bounds().unwrap().center();
    let pivot = cx.selection_transform_center().unwrap();
    assert!((aabb_center - want).hypot() > 10.0, "rotated uneven AABB centre shifts");
    assert!((pivot - want).hypot() < 1e-9, "transform centre stays fixed: {pivot:?} != {want:?}");

    let r = 80.0;
    let down = Point::new(want.x + r, want.y);
    let drag_at = Point::new(want.x, want.y - r);
    let mut t = create("rotate");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, down.x, down.y));
    let actions = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, drag_at.x, drag_at.y));
    let angle = match &actions[..] {
        [Action::Preview(cmd, p)] if cmd == "transform.rotate" => p["angle"].as_f64().unwrap(),
        other => panic!("{other:?}"),
    };
    assert!((angle - 90.0).abs() < 1e-4, "quarter-turn around the invariant pivot, got {angle}");
}

/// On a compact rectangle frame, resize handles take priority over the overlapping live-corner
/// widget hit zone (while clicking the widget itself still enters corner editing), and overlapping
/// handles on a tiny frame pick the closest handle rather than always handle 0.
#[test]
fn resize_handle_beats_overlapping_live_corner_widget_and_picks_closest_handle() {
    let mut d = Document::new(&NewDocument::default());
    let compact = add_rect(&mut d, Rect::new(100.0, 100.0, 300.0, 140.0));
    let s = Selection { items: vec![compact], ..Default::default() };
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let at = |x, y| spread_pt(&l, x, y);
    let mut t = create("selection");

    // Right-middle handle is at y = 120, live-corner widget at y = 111.5: y = 115 is inside both
    // hit zones, and must resize rather than open corner editing.
    let overlap = at(300.0, 115.0);
    assert_eq!(t.cursor(&cx, overlap, Mods::default()), Cursor::ResizeH);
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, overlap.x, overlap.y)), vec![Action::Begin("Resize".into())]);
    let drag = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, overlap.x - 20.0, overlap.y));
    assert!(matches!(drag.as_slice(), [Action::Preview(cmd, _)] if cmd == "transform.resize"), "{drag:?}");
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, overlap.x - 20.0, overlap.y)), vec![Action::Commit]);

    // Clicking the live-corner widget itself still enters corner editing.
    let widget = at(300.0, 111.5);
    assert_eq!(t.cursor(&cx, widget, Mods::default()), Cursor::Arrow);
    assert_eq!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, widget.x, widget.y)), vec![Action::Handled]);
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Up, widget.x, widget.y)).is_empty());

    // On a very small frame whose handles overlap, aiming at the right-middle handle grabs it
    // instead of the earlier top-left handle.
    let tiny = add_rect(&mut d, Rect::new(100.0, 200.0, 108.0, 208.0));
    let s2 = Selection { items: vec![tiny], ..Default::default() };
    let cx2 = ctx(&d, &s2, &c, &l);
    let right_mid = at(108.0, 204.0);
    assert_eq!(t.cursor(&cx2, right_mid, Mods::default()), Cursor::ResizeH);
}

/// A press on the lower-end corner of a table laid out in one fragment resizes the whole table,
/// not the bottom or end edge that meet there.
#[test]
fn corner_drag_previews_resize_table() {
    let (d, id) = table_frame(0.0);
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let it = d.item(id).unwrap();
    let cs = c.get(&d, it.text_frame().unwrap().story, None);
    let r = cs.frames[0].tables[0].rect;
    let xf = cx.item_canvas_xf(id).unwrap() * d.text_xf(it);
    let corner = xf * Point::new(r.x1 + 1.0, r.y1 + 1.0);
    let dragged = xf * Point::new(r.x1 + 21.0, r.y1 + 11.0);
    let mut t = create("type");
    assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, corner.x, corner.y)).is_empty());
    let a = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, dragged.x, dragged.y));
    let Some(Action::Preview(cmd, p)) = a.last() else { panic!("{a:?}") };
    assert_eq!(cmd, "table.resizeTable");
    assert!(p["dx"].as_f64().unwrap() > 0.0 && p["dy"].as_f64().unwrap() > 0.0, "{p}");
    let up = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, dragged.x, dragged.y));
    assert!(matches!(up.as_slice(), [Action::Preview(cmd, _), Action::Commit] if cmd == "table.resizeTable"), "{up:?}");
}

/// A table wider than its frame overflows it. Its far column border and lower-end corner lie
/// outside the frame's outline and still start a resize, unless another object covers them.
#[test]
fn overflowing_table_border_and_corner_start_resizes() {
    let mut d = Document::new(&NewDocument::default());
    let layer = d.default_layer();
    let (id, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 300.0, 400.0), layer, "", ParaFormat::default()).unwrap();
    let tid = d.alloc();
    d.story_mut(sid).unwrap().insert_table(0, designcraft_doc::Table::new(tid, 3, 3, 0, 0, 360.0));
    let c = Cache::new();
    let cs = c.get(&d, sid, None);
    let frag = &cs.frames[0].tables[0];
    let (r, last) = (frag.rect, frag.cell(1, 2).unwrap().rect);
    let it = d.item(id).unwrap();
    let inner = d.text_xf(it);
    let (corner_in, border_in) = (Point::new(r.x1 + 1.0, r.y1 + 1.0), Point::new(last.x1 + 1.0, (last.y0 + last.y1) / 2.0));
    let drag = |d: &Document, at: Point| {
        let (s, l) = (Selection::default(), CanvasLayout::new(d, false));
        let cx = ctx(d, &s, &c, &l);
        let xf = cx.item_canvas_xf(id).unwrap() * inner;
        let (from, to) = (xf * at, xf * Point::new(at.x + 20.0, at.y + 10.0));
        let mut t = create("type");
        t.pointer(&cx, &PointerEvent::new(PointerKind::Down, from.x, from.y));
        t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, to.x, to.y))
    };
    let previewed = |a: &[Action]| match a.last() {
        Some(Action::Preview(cmd, _)) => cmd.clone(),
        _ => String::new(),
    };
    // Both points lie outside the frame (right edge at 300) by more than the hit tolerance.
    assert!((inner * corner_in).x > 310.0 && (inner * border_in).x > 310.0, "the table overflows the frame: {r:?}");
    assert_eq!(previewed(&drag(&d, corner_in)), "table.resizeTable");
    let a = drag(&d, border_in);
    assert_eq!(previewed(&a), "table.resizeBorder", "{a:?}");
    assert!(matches!(a.last(), Some(Action::Preview(_, p)) if p["index"] == 2), "{a:?}");
    // With the last column selected, a press on its overflowing cell drags the column.
    {
        let cells = designcraft_doc::TableSel { story: sid, table: tid, range: designcraft_doc::CellRange::new(0, 2, 2, 2) };
        let (s, l) = (Selection { cells: Some(cells), ..Default::default() }, CanvasLayout::new(&d, false));
        let cx = ctx(&d, &s, &c, &l);
        let xf = cx.item_canvas_xf(id).unwrap() * inner;
        let (from, to) = (xf * last.center(), xf * Point::new(last.center().x, r.y0 + 2.0));
        assert!((inner * last.center()).x > 310.0, "the cell lies outside the frame");
        let mut t = create("type");
        assert_eq!(t.cursor(&cx, from, Mods::default()), Cursor::Move);
        assert!(t.pointer(&cx, &PointerEvent::new(PointerKind::Down, from.x, from.y)).is_empty());
        t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, to.x, to.y));
        let up = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, to.x, to.y));
        assert!(matches!(&up[..], [Action::Exec(cmd, p)] if cmd == "table.dropCells" && p["frame"] == id.0), "{up:?}");
    }
    // An object in front of the overflowing part takes the press.
    let (corner, border) = (inner * corner_in, inner * border_in);
    add_rect(&mut d, Rect::new(corner.x - 10.0, border.y - 10.0, corner.x + 10.0, corner.y + 10.0));
    assert_ne!(previewed(&drag(&d, corner_in)), "table.resizeTable");
    assert_ne!(previewed(&drag(&d, border_in)), "table.resizeBorder");
}

/// Marquee selection selects horizontal and vertical zero-thickness lines inside the pasteboard,
/// while rejecting anchors on the pasteboard boundary for a disjoint marquee outside it and
/// ignoring guides placed outside the spread's pasteboard.
#[test]
fn marquee_selects_lines_and_ignores_off_pasteboard_anchors_and_guides() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let h_line = ItemId(d.alloc());
    d.insert_item(
        SpreadRef::Doc(0),
        Item::new(h_line, lid, designcraft_doc::Shape::GraphicLine, shapes::line(Point::new(100.0, 200.0), Point::new(240.0, 200.0))),
        None,
    )
    .unwrap();
    let v_line = ItemId(d.alloc());
    d.insert_item(
        SpreadRef::Doc(0),
        Item::new(v_line, lid, designcraft_doc::Shape::GraphicLine, shapes::line(Point::new(170.0, 140.0), Point::new(170.0, 260.0))),
        None,
    )
    .unwrap();
    let layout = CanvasLayout::new(&d, false);
    let pb = layout.slots[0].pasteboard;
    // Small rect flush against the left pasteboard edge, plus a spread guide outside the right edge.
    let edge_box = add_rect(&mut d, Rect::new(pb.x0, 100.0, pb.x0 + 20.0, 120.0));
    std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].guides.push(designcraft_doc::Guide {
        orientation: designcraft_doc::Orientation::Vertical,
        position: pb.x1 + 200.0,
        spread: true,
        locked: false,
        layer: None,
        liquid: false,
    });
    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);

    // Selection marquee over both horizontal and vertical lines selects both.
    let mut sel = create("selection");
    sel.pointer(&cx, &PointerEvent::new(PointerKind::Down, 120.0, 150.0));
    sel.pointer(&cx, &PointerEvent::new(PointerKind::Drag, 220.0, 240.0));
    let up = sel.pointer(&cx, &PointerEvent::new(PointerKind::Up, 220.0, 240.0));
    let ids = match &up[..] {
        [Action::Exec(cmd, p)] if cmd == "selection.set" => p["ids"].as_array().unwrap().clone(),
        other => panic!("{other:?}"),
    };
    assert!(ids.contains(&serde_json::json!(h_line.0)), "horizontal line selected: {ids:?}");
    assert!(ids.contains(&serde_json::json!(v_line.0)), "vertical line selected: {ids:?}");

    // Direct-selection marquee strictly left of the pasteboard must not select anchors at `pb.x0`.
    let mut direct = create("directSelection");
    direct.pointer(&cx, &PointerEvent::new(PointerKind::Down, pb.x0 - 100.0, 80.0));
    direct.pointer(&cx, &PointerEvent::new(PointerKind::Drag, pb.x0 - 50.0, 140.0));
    let up_direct = direct.pointer(&cx, &PointerEvent::new(PointerKind::Up, pb.x0 - 50.0, 140.0));
    match &up_direct[..] {
        [Action::Exec(cmd, p)] if cmd == "selection.set" => {
            assert!(p["ids"].as_array().unwrap().is_empty(), "must not hit edge box {edge_box:?}: {p}");
        }
        other => panic!("{other:?}"),
    }

    // Marquee over blank canvas right of the pasteboard must not select the off-pasteboard guide.
    let mut sel_g = create("selection");
    sel_g.pointer(&cx, &PointerEvent::new(PointerKind::Down, pb.x1 + 150.0, 50.0));
    sel_g.pointer(&cx, &PointerEvent::new(PointerKind::Drag, pb.x1 + 250.0, 250.0));
    let up_g = sel_g.pointer(&cx, &PointerEvent::new(PointerKind::Up, pb.x1 + 250.0, 250.0));
    assert!(
        matches!(&up_g[..], [Action::Exec(cmd, p)] if cmd == "selection.set" && p["ids"].as_array().unwrap().is_empty()),
        "off-pasteboard guide must not be selected: {up_g:?}"
    );
}

#[test]
fn multi_spread_move_clamps_each_item_to_its_own_pasteboard_and_skips_locked() {
    let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..Default::default() });
    std::sync::Arc::make_mut(&mut d.spreads[1]).pages[0].height = 1000.0;
    let a = add_rect(&mut d, Rect::new(100.0, 100.0, 120.0, 120.0));
    let lid = d.default_layer();
    let b = ItemId(d.alloc());
    d.insert_item(SpreadRef::Doc(1), Item::new(b, lid, Shape::Rectangle, shapes::rectangle(Rect::new(100.0, 950.0, 120.0, 970.0))), None).unwrap();

    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let pb0 = l.xf(SpreadRef::Doc(0)).inverse().transform_rect_bbox(l.slots[0].pasteboard);
    let pb1 = l.xf(SpreadRef::Doc(1)).inverse().transform_rect_bbox(l.slots[1].pasteboard);
    assert!(950.0 > pb0.y1 && 970.0 < pb1.y1);

    // Dragging on spread 0 with b on taller spread 1 must not clamp b against spread 0's pasteboard.
    let s_ab = Selection::items(vec![a, b]);
    let cx_ab = ctx(&d, &s_ab, &c, &l);
    let p0 = l.to_canvas(SpreadRef::Doc(0), Point::new(110.0, 110.0));
    let mut t = create("selection");
    t.pointer(&cx_ab, &PointerEvent::new(PointerKind::Down, p0.x, p0.y));
    let drag_ok = t.pointer(&cx_ab, &PointerEvent::new(PointerKind::Drag, p0.x, p0.y + 10.0));
    let Some(Action::Preview(cmd, p)) = drag_ok.last() else { panic!("{drag_ok:?}") };
    assert_eq!(cmd, "transform.move");
    assert!(p.get("toSpread").is_none());
    assert!((p["dy"].as_f64().unwrap() - 10.0).abs() < 1e-6, "dy must not falsely clamp to spread 0: {p}");

    // Dragging further down past spread 1's bottom pasteboard edge still clamps b to spread 1's pasteboard.
    let drag_clamped = t.pointer(&cx_ab, &PointerEvent::new(PointerKind::Drag, p0.x, p0.y + 150.0));
    let Some(Action::Preview(_, p)) = drag_clamped.last() else { panic!("{drag_clamped:?}") };
    let dy = p["dy"].as_f64().unwrap();
    assert!(dy > 10.0 && dy < 150.0, "clamped below raw drag: {p}");
    assert!(950.0 + dy < pb1.y1 && 970.0 + dy > pb1.y1, "b stays overlapping spread 1's bottom pasteboard edge: {p}");

    // Locked items stay stationary in transform.move and must not restrict unlocked items' drag.
    let locked_edge = ItemId(d.alloc());
    let mut locked_item = Item::new(locked_edge, lid, Shape::Rectangle, shapes::rectangle(Rect::new(pb0.x1 - 20.0, 100.0, pb0.x1, 120.0)));
    locked_item.locked = true;
    d.insert_item(SpreadRef::Doc(0), locked_item, None).unwrap();
    let s_locked = Selection::items(vec![a, locked_edge]);
    let cx_locked = ctx(&d, &s_locked, &c, &l);
    let mut t2 = create("selection");
    t2.pointer(&cx_locked, &PointerEvent::new(PointerKind::Down, p0.x, p0.y));
    let drag_locked = t2.pointer(&cx_locked, &PointerEvent::new(PointerKind::Drag, p0.x + 100.0, p0.y));
    let Some(Action::Preview(_, p)) = drag_locked.last() else { panic!("{drag_locked:?}") };
    assert!((p["dx"].as_f64().unwrap() - 100.0).abs() < 1e-6, "locked item must not clamp unlocked drag: {p}");
}

#[test]
fn vertical_drag_leaves_an_object_already_past_the_pasteboard_sideways_where_it_is() {
    let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let l0 = CanvasLayout::new(&d, false);
    let pb = l0.xf(SpreadRef::Doc(0)).inverse().transform_rect_bbox(l0.slots[0].pasteboard);
    // Mostly past the right pasteboard edge, with a sliver inside to grab.
    let r = add_rect(&mut d, Rect::new(pb.x1 - 11.0, 100.0, pb.x1 + 49.0, 400.0));
    let s = Selection::items(vec![r]);
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let p0 = l.to_canvas(SpreadRef::Doc(0), Point::new(pb.x1 - 5.5, 150.0));
    let mut t = create("selection");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p0.x, p0.y));
    let drag = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p0.x, p0.y + 30.0));
    let Some(Action::Preview(_, p)) = drag.last() else { panic!("{drag:?}") };
    assert_eq!(p["dx"].as_f64(), Some(0.0), "{p}");
    assert!((p["dy"].as_f64().unwrap() - 30.0).abs() < 1e-6, "{p}");
    // A little hand drift outward is held, not turned into a jump back to the edge; drift inward moves.
    let drift_out = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p0.x + 1.0, p0.y + 30.0));
    let Some(Action::Preview(_, p_out)) = drift_out.last() else { panic!("{drift_out:?}") };
    assert_eq!(p_out["dx"].as_f64(), Some(0.0), "{p_out}");
    let drift_in = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p0.x - 1.0, p0.y + 30.0));
    let Some(Action::Preview(_, p_in)) = drift_in.last() else { panic!("{drift_in:?}") };
    assert!((p_in["dx"].as_f64().unwrap() + 1.0).abs() < 1e-6, "{p_in}");
}

#[test]
fn pasteboard_clamp_clears_invalidated_snap_guides_and_keeps_valid_axis() {
    let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let l0 = CanvasLayout::new(&d, false);
    let pb = l0.xf(SpreadRef::Doc(0)).inverse().transform_rect_bbox(l0.slots[0].pasteboard);
    let r1_top = 200.0;
    let r2_left = pb.x1 - 50.0;
    let target_y_top = 240.0;
    let raw_dx = 99.0;
    let raw_dy = (target_y_top - r1_top) + 1.0;
    let r1 = add_rect(&mut d, Rect::new(pb.x1 - 130.0, r1_top, pb.x1 - 110.0, r1_top + 20.0));
    let r2 = add_rect(&mut d, Rect::new(r2_left, r1_top, r2_left + 20.0, r1_top + 20.0));
    let _target_x = add_rect(&mut d, Rect::new(pb.x1 - 30.0, 300.0, pb.x1 - 10.0, 320.0));
    let _target_y = add_rect(&mut d, Rect::new(100.0, target_y_top, 140.0, target_y_top + 20.0));

    let s = Selection::items(vec![r1, r2]);
    let (c, l) = (Cache::new(), CanvasLayout::new(&d, false));
    let mut cx = dims_ctx(&d, &s, &c, &l, true);
    cx.snap.smart_dimensions = false;
    cx.snap.smart_spacing = false;
    let p0 = l.to_canvas(SpreadRef::Doc(0), Point::new(pb.x1 - 120.0, r1_top + 10.0));

    // X snaps to target_x, then the pasteboard clamp pulls it back so r2 stays overlapping pb.x1; X guide is cleared.
    let mut t = create("selection");
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, p0.x, p0.y));
    let drag_x = t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p0.x + raw_dx, p0.y));
    let Some(Action::Preview(_, px)) = drag_x.last() else { panic!("{drag_x:?}") };
    let dx = px["dx"].as_f64().unwrap();
    assert!(dx > 0.0 && dx < raw_dx, "pasteboard clamp pulled X back short of the raw drag: {px}");
    assert!(r2_left + dx < pb.x1, "r2 stays overlapping the pasteboard: {px}");
    assert!(t.overlays(&cx).is_empty(), "invalidated X guide must be cleared: {:?}", t.overlays(&cx));

    // When Y also snaps to target_y (uncorrected by clamp), only the invalidated X guide is dropped.
    let mut t2 = create("selection");
    t2.pointer(&cx, &PointerEvent::new(PointerKind::Down, p0.x, p0.y));
    let drag_xy = t2.pointer(&cx, &PointerEvent::new(PointerKind::Drag, p0.x + raw_dx, p0.y + raw_dy));
    let Some(Action::Preview(_, pxy)) = drag_xy.last() else { panic!("{drag_xy:?}") };
    let dx2 = pxy["dx"].as_f64().unwrap();
    let dy2 = pxy["dy"].as_f64().unwrap();
    assert!(dx2 > 0.0 && dx2 < raw_dx && r2_left + dx2 < pb.x1, "X clamped inside pasteboard: {pxy}");
    assert!(dy2 < raw_dy && (r1_top + dy2 - target_y_top).abs() < 1e-6, "Y snapped onto target_y: {pxy}");
    let overlays = t2.overlays(&cx);
    let guides: Vec<_> = overlays
        .iter()
        .filter_map(|o| match o {
            Overlay::Guide { a, b } => Some((*a, *b)),
            _ => None,
        })
        .collect();
    assert_eq!(guides.len(), 1, "expected only valid horizontal Y guide, got {guides:?}");
    let y_canvas = l.to_canvas(SpreadRef::Doc(0), Point::new(0.0, target_y_top)).y;
    assert!(
        (guides[0].0.y - y_canvas).abs() < 1e-4 && (guides[0].1.y - y_canvas).abs() < 1e-4,
        "expected horizontal guide at y={y_canvas}, got {guides:?}"
    );
}

#[test]
fn marquee_selects_stroke_visible_inside_pasteboard() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let l0 = CanvasLayout::new(&d, false);
    let pb = l0.xf(SpreadRef::Doc(0)).inverse().transform_rect_bbox(l0.slots[0].pasteboard);

    let h_line = ItemId(d.alloc());
    let mut line_item = Item::new(h_line, lid, Shape::GraphicLine, shapes::line(Point::new(100.0, pb.y0 - 38.0), Point::new(240.0, pb.y0 - 38.0)));
    line_item.stroke = Stroke { weight: 100.0, swatch: "Black".into(), ..Default::default() };
    d.insert_item(SpreadRef::Doc(0), line_item, None).unwrap();

    let mut child = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(300.0, pb.y0 - 60.0, 380.0, pb.y0 - 40.0)));
    child.stroke = Stroke { weight: 100.0, swatch: "Black".into(), ..Default::default() };
    let grp = ItemId(d.alloc());
    let mut group_item = Item::new(grp, lid, Shape::Group, designcraft_geom::PathData::default());
    group_item.content = designcraft_doc::Content::Group { items: vec![Arc::new(child)] };
    d.insert_item(SpreadRef::Doc(0), group_item, None).unwrap();

    let (s, c, l) = (Selection::default(), Cache::new(), CanvasLayout::new(&d, false));
    let cx = ctx(&d, &s, &c, &l);
    let pt = |x, y| l.to_canvas(SpreadRef::Doc(0), Point::new(x, y));

    // Marquee over the visible 10–12 pt stroke strips inside the top pasteboard edge selects both.
    let mut t = create("selection");
    let (a, b) = (pt(80.0, pb.y0 + 1.0), pt(400.0, pb.y0 + 15.0));
    t.pointer(&cx, &PointerEvent::new(PointerKind::Down, a.x, a.y));
    t.pointer(&cx, &PointerEvent::new(PointerKind::Drag, b.x, b.y));
    let up = t.pointer(&cx, &PointerEvent::new(PointerKind::Up, b.x, b.y));
    let ids = match &up[..] {
        [Action::Exec(cmd, p)] if cmd == "selection.set" => p["ids"].as_array().unwrap().clone(),
        other => panic!("{other:?}"),
    };
    assert!(ids.contains(&serde_json::json!(h_line.0)), "stroke-visible line selected: {ids:?}");
    assert!(ids.contains(&serde_json::json!(grp.0)), "stroke-visible group selected: {ids:?}");

    // Marquee strictly above the pasteboard boundary rejects both clipped strokes.
    let mut t2 = create("selection");
    let (oa, ob) = (pt(80.0, pb.y0 - 30.0), pt(400.0, pb.y0 - 5.0));
    t2.pointer(&cx, &PointerEvent::new(PointerKind::Down, oa.x, oa.y));
    t2.pointer(&cx, &PointerEvent::new(PointerKind::Drag, ob.x, ob.y));
    let up2 = t2.pointer(&cx, &PointerEvent::new(PointerKind::Up, ob.x, ob.y));
    assert!(
        matches!(&up2[..], [Action::Exec(cmd, p)] if cmd == "selection.set" && p["ids"].as_array().unwrap().is_empty()),
        "off-pasteboard stroke strip must not be selected: {up2:?}"
    );
}
