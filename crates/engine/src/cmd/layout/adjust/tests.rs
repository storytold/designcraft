use std::sync::Arc;

use designcraft_doc::{AssetId, Content, Fill, Fitting, Graphic, Item, ItemId, LayerId, Page, PageId, PageSide, Spread, StoryId};
use designcraft_geom::{Affine, PathData, Point, Rect, SubPath, Vec2, shapes};
use serde_json::{Value, json};

use super::place::{clear_of, overlaps, visible_extent};
use super::{AdjustOptions, LayoutSnapshot, adjust_layout};
use crate::Session;

fn open(params: Value) -> Session {
    let mut s = Session::new();
    s.execute("file.new", &params).unwrap();
    s
}

/// One 600 × 800 pt page with 36 pt margins.
fn page() -> Session {
    open(json!({"pages": 1, "facingPages": false, "width": 600, "height": 800, "margins": 36}))
}

fn frame_on(s: &mut Session, spread: usize, rect: [f64; 4]) -> ItemId {
    ItemId(s.execute("frame.create", &json!({"spread": spread, "rect": rect})).unwrap()["id"].as_u64().unwrap())
}

fn frame(s: &mut Session, rect: [f64; 4]) -> ItemId {
    frame_on(s, 0, rect)
}

fn change(s: &mut Session, id: ItemId, f: impl FnOnce(&mut Item)) {
    s.edit(|d, _| {
        f(d.item_mut(id).unwrap());
        Ok(())
    })
    .unwrap();
}

fn guide(s: &mut Session, orientation: &str, position: f64) {
    s.execute("guide.add", &json!({"spread": 0, "page": 0, "orientation": orientation, "position": position})).unwrap();
}

fn guides(s: &Session) -> Vec<f64> {
    s.doc().unwrap().doc.spreads[0].pages[0].guides.iter().map(|g| g.position).collect()
}

fn bounds(s: &Session, id: ItemId) -> Rect {
    s.doc().unwrap().doc.item(id).unwrap().bounds()
}

fn undo(s: &mut Session) {
    s.execute("edit.undo", &json!({})).unwrap();
}

#[track_caller]
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6, "{a} is not {b}");
}

#[track_caller]
fn near_rect(a: Rect, b: Rect) {
    assert!([a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1].iter().all(|d| d.abs() < 1e-6), "{a:?} is not {b:?}");
}

#[test]
fn edges_on_the_page_bleed_and_margin_stay_on_them() {
    let mut s = page();
    s.execute("layout.documentSetup", &json!({"bleed": 9})).unwrap();
    let full = frame(&mut s, [0.0, 0.0, 600.0, 120.0]);
    let bled = frame(&mut s, [-9.0, 700.0, 609.0, 809.0]);
    let text_edge = frame(&mut s, [36.0, 200.0, 300.0, 300.0]);
    let before = [full, bled, text_edge].map(|id| bounds(&s, id));
    s.execute("layout.adjust", &json!({"width": 500, "margins": {"top": 36, "bottom": 36, "inside": 50, "outside": 36}})).unwrap();
    let (a, b) = (bounds(&s, full), bounds(&s, bled));
    near(a.x0, 0.0);
    near(a.x1, 500.0);
    near(b.x0, -9.0);
    near(b.x1, 509.0);
    near(b.y1, 809.0);
    near(bounds(&s, text_edge).x0, 50.0);
    undo(&mut s);
    assert_eq!([full, bled, text_edge].map(|id| bounds(&s, id)), before);
}

#[test]
fn a_picture_across_both_pages_goes_on_filling_them() {
    let mut s = open(json!({"pages": 3, "facingPages": true, "width": 600, "height": 800, "margins": 36}));
    let id = frame_on(&mut s, 1, [0.0, 0.0, 1200.0, 800.0]);
    s.execute("layout.adjust", &json!({"width": 700, "height": 900})).unwrap();
    near_rect(bounds(&s, id), Rect::new(0.0, 0.0, 1400.0, 900.0));
    undo(&mut s);
    // Into the bleed on both outer sides, which grows with the change.
    s.execute("layout.documentSetup", &json!({"bleed": 9})).unwrap();
    let bled = frame_on(&mut s, 1, [-9.0, -9.0, 1209.0, 809.0]);
    s.execute("layout.adjust", &json!({"width": 700, "bleed": 12})).unwrap();
    near_rect(bounds(&s, bled), Rect::new(-12.0, -12.0, 1412.0, 812.0));
}

#[test]
fn ruler_guides_keep_to_their_line_or_their_place_between_two() {
    let mut s = page();
    for y in [36.0, 0.0, 418.0] {
        guide(&mut s, "horizontal", y);
    }
    guide(&mut s, "vertical", 100.0);
    s.edit(|d, _| {
        std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].guides[3].locked = true;
        Ok(())
    })
    .unwrap();
    let r = s
        .execute("layout.marginsAndColumns", &json!({"margins": {"top": 72, "bottom": 36, "inside": 72, "outside": 36}, "adjustLayout": true}))
        .unwrap();
    let g = guides(&s);
    near(g[0], 72.0);
    near(g[1], 0.0);
    assert!(g[2] > 418.0 && g[2] < 418.0 + 36.0, "{g:?}");
    near(g[3], 100.0);
    assert_eq!(r["adjusted"]["guidesMoved"], 2);
}

/// Rule 10 with a ruler guide: within the snap zone an edge goes with it, beyond it doesn't.
#[test]
fn edges_near_a_ruler_guide_go_with_it() {
    let mut s = page();
    guide(&mut s, "vertical", 200.0);
    guide(&mut s, "vertical", 400.0);
    let on = frame(&mut s, [201.0, 100.0, 400.0, 200.0]);
    let off = frame(&mut s, [204.0, 300.0, 390.0, 400.0]);
    s.execute("layout.marginsAndColumns", &json!({"margins": 72, "adjustLayout": true})).unwrap();
    // From the margin box 36..564 to 72..528.
    let by_margins = |x: f64| 72.0 + (x - 36.0) * 456.0 / 528.0;
    let g = guides(&s);
    near(g[0], by_margins(200.0));
    near(bounds(&s, on).x0, g[0] + 1.0);
    near(bounds(&s, on).x1, g[1]);
    near(bounds(&s, off).x0, by_margins(204.0));
}

fn place_image(s: &mut Session, id: ItemId, size: (f64, f64), xf: Affine) {
    let graphic = Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: AssetId(1),
        size,
        xf,
        clip: None,
        auto_fit: Fitting::None,
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Fill::none(),
        color: None,
    };
    change(s, id, |it| it.content = Content::Graphic(graphic));
}

#[test]
fn an_image_scales_by_one_factor_that_keeps_it_filling_or_inside_its_frame() {
    let mut s = page();
    s.execute("layout.marginsAndColumns", &json!({"margins": {"top": 36, "bottom": 36, "inside": 200, "outside": 200}})).unwrap();
    let filled = frame(&mut s, [200.0, 100.0, 400.0, 200.0]);
    place_image(&mut s, filled, (400.0, 200.0), Affine::translate((200.0, 100.0)) * Affine::scale(0.5));
    let small = frame(&mut s, [200.0, 300.0, 400.0, 400.0]);
    place_image(&mut s, small, (50.0, 50.0), Affine::translate((275.0, 325.0)));
    let wider = json!({"margins": {"top": 36, "bottom": 36, "inside": 150, "outside": 150}, "adjustLayout": true});
    let scale_of = |s: &Session, id: ItemId| s.doc().unwrap().doc.item(id).unwrap().graphic().unwrap().xf;

    s.execute("layout.marginsAndColumns", &wider).unwrap();
    near(bounds(&s, filled).width(), 300.0);
    let (big, little) = (scale_of(&s, filled), scale_of(&s, small));
    near(big.as_coeffs()[0], 0.5 * 1.5);
    near(big.as_coeffs()[3], 0.5 * 1.5);
    let centre = big * Point::new(200.0, 100.0);
    assert!((centre - bounds(&s, filled).center()).hypot() < 1e-6, "{centre:?}");
    near(little.as_coeffs()[0], 1.0);
}

#[test]
fn turned_and_round_objects_keep_their_proportions_where_a_plain_one_stretches() {
    let mut s = page();
    let plain = frame(&mut s, [100.0, 100.0, 200.0, 200.0]);
    let turned = frame(&mut s, [250.0, 100.0, 350.0, 160.0]);
    change(&mut s, turned, |it| it.xf = Affine::rotate_about(0.7, (300.0, 130.0)));
    let round = frame(&mut s, [400.0, 100.0, 500.0, 160.0]);
    change(&mut s, round, |it| it.path = shapes::ellipse(Rect::new(400.0, 100.0, 500.0, 160.0)));
    let rule = frame(&mut s, [36.0, 500.0, 564.0, 510.0]);
    change(&mut s, rule, |it| it.path = PathData::single(SubPath::polyline(&[Point::new(36.0, 500.0), Point::new(564.0, 500.0)], false)));
    let before = [turned, round].map(|id| bounds(&s, id));

    s.execute("layout.adjust", &json!({"height": 1000})).unwrap();
    assert!(bounds(&s, plain).height() > 101.0);
    for (id, was) in [turned, round].into_iter().zip(before) {
        let now = bounds(&s, id);
        near(now.width(), was.width());
        near(now.height(), was.height());
        near(now.center().x, was.center().x);
    }
    undo(&mut s);

    s.execute("layout.adjust", &json!({"width": 400})).unwrap();
    for (id, was) in [turned, round].into_iter().zip(before) {
        let now = bounds(&s, id);
        assert!(now.width() < was.width() - 1.0);
        near(now.width() / now.height(), was.width() / was.height());
    }
    // A level line stretches between its margins.
    near(bounds(&s, rule).x0, 36.0);
    near(bounds(&s, rule).x1, 364.0);
}

#[test]
fn a_group_moves_as_one_around_its_locked_member() {
    let mut s = page();
    let ids = [[50.0, 100.0, 100.0, 150.0], [120.0, 100.0, 170.0, 150.0], [200.0, 100.0, 260.0, 180.0]].map(|r| frame(&mut s, r));
    let hidden = frame(&mut s, [270.0, 100.0, 300.0, 150.0]);
    s.execute("object.group", &json!({"ids": [ids[0].0, ids[1].0, ids[2].0, hidden.0]})).unwrap();
    change(&mut s, ids[2], |it| it.locked = true);
    change(&mut s, hidden, |it| it.hidden = true);
    let (a, b, kept, h) = (bounds(&s, ids[0]), bounds(&s, ids[1]), bounds(&s, ids[2]), bounds(&s, hidden));
    let r = s.execute("layout.adjust", &json!({"width": 900, "height": 1000})).unwrap();
    let (a2, b2, h2) = (bounds(&s, ids[0]), bounds(&s, ids[1]), bounds(&s, hidden));
    let k = a2.width() / a.width();
    assert!(k > 1.1);
    // The width grows more than the height: a group keeps its proportions.
    near(a2.height() / a.height(), k);
    near((b2.x0 - a2.x1) / (b.x0 - a.x1), k);
    near((h2.x0 - b2.x1) / (h.x0 - b.x1), k);
    near_rect(bounds(&s, ids[2]), kept);
    assert_eq!((&r["adjusted"]["keptLocked"], &r["adjusted"]["keptHidden"]), (&json!(1), &json!(0)));
}

#[test]
fn pasteboard_objects_leave_a_page_that_reaches_them_and_are_not_pulled_back() {
    let mut s = open(json!({"pages": 3, "facingPages": true, "width": 600, "height": 800, "margins": 36}));
    // The left page of the spread grows to the left, away from the spine.
    let note = frame_on(&mut s, 1, [-120.0, 100.0, -20.0, 200.0]);
    let far = frame_on(&mut s, 1, [-700.0, 100.0, -500.0, 200.0]);
    s.execute("object.lock", &json!({"ids": [note.0]})).unwrap();
    let was = bounds(&s, far);
    let r = s.execute("layout.pageSize", &json!({"pages": [2], "width": 660, "adjustLayout": true})).unwrap();
    assert_eq!(r["adjusted"]["pasteboardCleared"], 1);
    let d = &s.doc().unwrap().doc;
    let page = d.spreads[1].pages[0].bounds();
    let extent = visible_extent(d.item(note).unwrap());
    assert!(!overlaps(extent, page), "{extent:?} is over {page:?}");
    near(extent.x1, page.x0);
    near(bounds(&s, note).width(), 100.0);
    near_rect(bounds(&s, far), was);
    let then = bounds(&s, note);
    s.execute("layout.pageSize", &json!({"pages": [2], "width": 600, "adjustLayout": true})).unwrap();
    near_rect(bounds(&s, note), then);
}

#[test]
fn hidden_objects_and_the_size_of_their_text_are_left_alone() {
    let mut s = page();
    let shown = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Shared"})).unwrap();
    let more = s.execute("frame.create", &json!({"rect": [36, 300, 300, 500], "content": "text", "text": ""})).unwrap();
    let story = StoryId(shown["story"].as_u64().unwrap());
    let ids = [&shown, &more].map(|v| ItemId(v["id"].as_u64().unwrap()));
    s.execute("text.thread", &json!({"from": ids[0].0, "to": ids[1].0})).unwrap();
    s.execute("object.hide", &json!({"ids": [ids[1].0]})).unwrap();
    let layer = s.execute("layer.new", &json!({"name": "Notes"})).unwrap()["id"].as_u64().unwrap();
    s.execute("layer.activate", &json!({"id": layer})).unwrap();
    let on_hidden_layer = frame(&mut s, [36.0, 600.0, 300.0, 700.0]);
    s.execute("layer.set", &json!({"id": layer, "visible": false})).unwrap();
    let before = [ids[1], on_hidden_layer].map(|id| bounds(&s, id));

    let r = s.execute("layout.marginsAndColumns", &json!({"margins": 72, "adjustLayout": true, "adjustFontSize": true})).unwrap();
    assert_eq!(r["adjusted"]["keptHidden"], 2);
    assert_eq!(r["adjusted"]["scaledText"], 0);
    assert_eq!([ids[1], on_hidden_layer].map(|id| bounds(&s, id)), before);
    near(bounds(&s, ids[0]).x0, 72.0);
    assert_eq!(s.doc().unwrap().doc.story(story).unwrap().char_format_of(0).over.size, None);
}

#[test]
fn margins_and_columns_scales_text_by_the_margin_box() {
    let mut s = page();
    let made = s.execute("frame.create", &json!({"rect": [36, 36, 564, 300], "content": "text", "text": "Text"})).unwrap();
    let story = StoryId(made["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": story.0, "anchor": 0, "focus": 4})).unwrap();
    s.execute("type.char", &json!({"attrs": {"size": 20.0}})).unwrap();
    s.execute("layout.marginsAndColumns", &json!({"margins": 72, "adjustLayout": true, "adjustFontSize": true})).unwrap();
    let size = s.doc().unwrap().doc.story(story).unwrap().char_format_of(0).over.size.unwrap();
    // 17.643 pt, to a tenth.
    assert_eq!(size, 17.6);
}

#[test]
fn a_new_column_count_keeps_objects_in_columns() {
    let mut s = page();
    s.execute("layout.marginsAndColumns", &json!({"columns": 2, "gutter": 12})).unwrap();
    let columns = |s: &Session| s.doc().unwrap().doc.page(0).unwrap().column_rects();
    let old = columns(&s);
    let first = frame(&mut s, [old[0].x0, 100.0, old[0].x1, 200.0]);
    let both = frame(&mut s, [old[0].x0, 300.0, old[1].x1, 400.0]);
    let second = frame(&mut s, [old[1].x0, 500.0, old[1].x1, 600.0]);
    s.execute("layout.marginsAndColumns", &json!({"columns": 3, "adjustLayout": true})).unwrap();
    let new = columns(&s);
    let spans = |s: &Session, id: ItemId, a: usize, b: usize| {
        near(bounds(s, id).x0, new[a].x0);
        near(bounds(s, id).x1, new[b].x1);
    };
    spans(&s, first, 0, 0);
    spans(&s, both, 0, 1);
    spans(&s, second, 1, 1);
}

#[test]
fn an_object_filling_a_page_of_one_column_goes_on_filling_the_margins() {
    let mut s = page();
    let id = frame(&mut s, [36.0, 100.0, 564.0, 200.0]);
    s.execute("layout.marginsAndColumns", &json!({"columns": 3, "adjustLayout": true})).unwrap();
    near_rect(bounds(&s, id), Rect::new(36.0, 100.0, 564.0, 200.0));
}

/// Rules 22 and 23: a command adjusts when `adjustLayout` is on, in its own undo step, and then says so.
#[test]
fn commands_adjust_only_when_asked() {
    let mut s = page();
    let id = frame(&mut s, [36.0, 100.0, 564.0, 200.0]);
    let was = bounds(&s, id);
    for (command, params) in [
        ("layout.pageSize", json!({"pages": [1], "width": 700})),
        ("layout.documentSetup", json!({"width": 700})),
        ("layout.documentSetup", json!({"margins": 72, "pages": 1, "startPage": 1})),
        ("layout.marginsAndColumns", json!({"margins": 72})),
    ] {
        for asked in [None, Some(false), Some(true)] {
            let mut params = params.clone();
            params["adjustLayout"] = json!(asked);
            let r = s.execute(command, &params).unwrap();
            let adjusts = asked == Some(true);
            assert_eq!((bounds(&s, id) != was, r.get("adjusted").is_some()), (adjusts, adjusts), "{command} {params}: {r}");
            undo(&mut s);
            assert_eq!(bounds(&s, id), was, "{command} {params}: one undo step");
        }
    }
}

#[test]
fn another_parent_adjusts_the_pages_that_take_its_margins() {
    let mut s = open(json!({"pages": 2, "facingPages": false, "width": 600, "height": 800, "margins": 36}));
    s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
    s.execute("layout.marginsAndColumns", &json!({"parent": "B", "margins": 72})).unwrap();
    s.execute("layout.marginsAndColumns", &json!({"pages": [1], "margins": 36})).unwrap();
    let ids = [0, 1].map(|sp| frame_on(&mut s, sp, [36.0, 36.0, 564.0, 764.0]));
    let was = bounds(&s, ids[1]);
    s.execute("layout.pages.applyParent", &json!({"pages": [0, 1], "parent": "B", "adjustLayout": true})).unwrap();
    near_rect(bounds(&s, ids[0]), Rect::new(72.0, 72.0, 528.0, 728.0));
    near_rect(bounds(&s, ids[1]), was);
    undo(&mut s);
    near_rect(bounds(&s, ids[0]), was);
}

/// Rule 24.
#[test]
fn a_page_with_a_page_rule_follows_it_unless_an_adjustment_is_asked_for() {
    let mut s = open(json!({"pages": 2, "facingPages": false, "width": 600, "height": 800, "margins": 36}));
    let ids = [0, 1].map(|sp| frame_on(&mut s, sp, [36.0, 36.0, 564.0, 764.0]));
    let was = bounds(&s, ids[0]);
    s.execute("liquid.pageRule", &json!({"rule": "reCenter", "pages": [2]})).unwrap();
    let centred = Rect::new(86.0, 36.0, 614.0, 764.0);
    for (command, params) in [("layout.pageSize", json!({"pages": [1, 2], "width": 700})), ("layout.documentSetup", json!({"width": 700}))] {
        s.execute(command, &params).unwrap();
        near_rect(bounds(&s, ids[0]), was);
        near_rect(bounds(&s, ids[1]), centred);
        undo(&mut s);
    }
    s.execute("layout.pageSize", &json!({"pages": [2], "width": 700, "adjustLayout": true})).unwrap();
    near_rect(bounds(&s, ids[1]), Rect::new(36.0, 36.0, 664.0, 764.0));
}

/// designcraft#4492.
#[test]
fn without_an_adjustment_objects_and_guides_keep_their_place_on_their_page() {
    for width in [700.0, 300.0] {
        let mut s = open(json!({"pages": 3, "facingPages": true, "width": 612, "height": 792, "margins": 36}));
        let frames = [[550.0, 100.0, 600.0, 200.0], [750.0, 100.0, 850.0, 200.0]].map(|r| frame_on(&mut s, 1, r));
        s.execute("guide.add", &json!({"spread": 1, "page": 1, "orientation": "vertical", "position": 800})).unwrap();
        s.execute("layout.documentSetup", &json!({"width": width})).unwrap();
        let right = &s.doc().unwrap().doc.spreads[1].pages[1];
        near(right.x, width);
        near(right.guides[0].position - right.x, 800.0 - 612.0);
        near(bounds(&s, frames[1]).x0 - right.x, 750.0 - 612.0);
        near(bounds(&s, frames[0]).x0, 550.0);
    }
}

/// Without an adjustment: resizing before regrouping gave the object to the page that moved under it.
#[test]
fn splitting_a_spread_into_narrower_pages_leaves_each_object_with_its_page() {
    let mut s = open(json!({"pages": 3, "facingPages": true, "width": 612, "height": 792, "margins": 36}));
    let pages = [0, 1].map(|i| s.doc().unwrap().doc.spreads[1].pages[i].id);
    let frames = [[550.0, 100.0, 600.0, 200.0], [750.0, 100.0, 850.0, 200.0]].map(|r| frame_on(&mut s, 1, r));
    s.execute("layout.documentSetup", &json!({"facingPages": false, "width": 300})).unwrap();
    let d = &s.doc().unwrap().doc;
    for ((id, page), offset) in frames.into_iter().zip(pages).zip([550.0, 750.0 - 612.0]) {
        let sp = d.spreads.iter().find(|sp| sp.items.iter().any(|it| it.id == id)).unwrap();
        assert_eq!(sp.pages.iter().map(|p| p.id).collect::<Vec<_>>(), [page]);
        near(d.item(id).unwrap().bounds().x0 - sp.pages[0].x, offset);
    }
}

#[test]
fn locks_hold_unless_the_command_adjusts_locked_content() {
    let mut s = page();
    let id = frame(&mut s, [36.0, 100.0, 300.0, 200.0]);
    s.execute("object.lock", &json!({"ids": [id.0]})).unwrap();
    let was = bounds(&s, id);
    let run = |s: &mut Session, params: Value| {
        let r = s.execute("layout.adjust", &params).unwrap();
        let out = (bounds(s, id) != was, r["adjusted"]["keptLocked"].as_u64());
        undo(s);
        out
    };
    assert_eq!(run(&mut s, json!({"margins": 72})), (false, Some(1)));
    assert_eq!(run(&mut s, json!({"margins": 72, "adjustLockedContent": true})), (true, Some(0)));
    assert_eq!(run(&mut s, json!({"margins": 72, "adjustLockedContent": false})), (false, Some(1)));
}

#[test]
fn margins_that_stop_fitting_refuse_the_command_and_change_nothing() {
    let mut s = page();
    let id = frame(&mut s, [36.0, 100.0, 564.0, 200.0]);
    let before = s.doc().unwrap().doc.clone();
    for (command, params) in [
        ("layout.pageSize", json!({"pages": [1], "width": 72, "adjustLayout": true})),
        ("layout.documentSetup", json!({"width": 60, "adjustLayout": true})),
        ("layout.marginsAndColumns", json!({"margins": 400, "adjustLayout": true})),
    ] {
        assert!(s.execute(command, &params).is_err(), "{command}");
        assert_eq!(s.doc().unwrap().doc, before, "{command}");
    }
    // Without an adjustment the size is free.
    s.execute("layout.pageSize", &json!({"pages": [1], "width": 60})).unwrap();
    near(bounds(&s, id).x0, 36.0);
}

/// Groups nested past the depth that is walked.
#[test]
fn a_very_deep_group_stays_whole() {
    let mut s = page();
    let ids = [[50.0, 100.0, 150.0, 200.0], [200.0, 100.0, 300.0, 200.0]].map(|r| frame(&mut s, r));
    let mut group = s.execute("object.group", &json!({"ids": [ids[0].0, ids[1].0]})).unwrap()["id"].as_u64().unwrap();
    s.edit(|d, _| {
        for _ in 0..70 {
            let id = ItemId(d.alloc());
            let inner = std::sync::Arc::new(d.item(ItemId(group)).unwrap().clone());
            let outer = d.item_mut(ItemId(group)).unwrap();
            outer.id = id;
            outer.content = Content::Group { items: vec![inner] };
            group = id.0;
        }
        Ok(())
    })
    .unwrap();
    s.execute("layout.adjust", &json!({"width": 900, "margins": 100})).unwrap();
    // The members' bounds on the page, through the groups around them.
    let d = &s.doc().unwrap().doc;
    let (mut it, mut xf) = (d.item(ItemId(group)).unwrap(), Affine::IDENTITY);
    while it.children().len() == 1 {
        xf *= it.xf;
        it = &it.children()[0];
    }
    xf *= it.xf;
    let [a, b] = [0, 1].map(|i| it.children()[i].bounds_under(xf).unwrap());
    assert!(a.is_finite() && b.is_finite() && a.width() > 1.0);
    near((b.x0 - a.x1) / a.width(), 0.5);
}

#[test]
fn a_gradient_drawn_across_an_object_follows_it() {
    // Free, a member of a group, and a locked member of a page that moves in its spread.
    let mut s = open(json!({"pages": 3, "facingPages": true, "width": 600, "height": 800, "margins": 36}));
    let ids = [[700.0, 100.0, 800.0, 200.0], [900.0, 100.0, 1000.0, 200.0], [900.0, 300.0, 1000.0, 400.0]].map(|r| frame_on(&mut s, 1, r));
    for id in ids {
        change(&mut s, id, |it| {
            let b = it.inner_bounds();
            let v = Some([b.x0, b.y0, b.x1, b.y1]);
            (it.fill.gradient_vector, it.stroke.gradient_vector) = (v, v);
        });
    }
    s.execute("object.group", &json!({"ids": [ids[1].0, ids[2].0]})).unwrap();
    change(&mut s, ids[2], |it| it.locked = true);
    s.execute("layout.adjust", &json!({"width": 900, "height": 1000})).unwrap();
    for id in ids {
        let d = &s.doc().unwrap().doc;
        let it = d.item(id).unwrap();
        let b = it.inner_bounds();
        for v in [it.fill.gradient_vector, it.stroke.gradient_vector] {
            let [x0, y0, x1, y1] = v.unwrap();
            near_rect(Rect::new(x0, y0, x1, y1), b);
        }
    }
}

#[test]
fn a_gradient_feather_drawn_across_an_object_follows_it() {
    let mut s = page();
    let picture = frame(&mut s, [100.0, 100.0, 200.0, 200.0]);
    place_image(&mut s, picture, (100.0, 100.0), Affine::translate((100.0, 100.0)));
    let made = s.execute("frame.create", &json!({"rect": [300, 100, 400, 200], "content": "text", "text": "Text"})).unwrap();
    let text = ItemId(made["id"].as_u64().unwrap());
    let members = [[100.0, 300.0, 200.0, 400.0], [300.0, 300.0, 400.0, 400.0]].map(|r| frame(&mut s, r));
    s.execute("object.group", &json!({"ids": [members[0].0, members[1].0]})).unwrap();
    let group = s.doc().unwrap().doc.spreads[0].items.iter().find(|it| it.is_group()).unwrap().id;
    // Corner to corner of what the object covers, in its own space.
    let corners = |it: &Item| {
        let (back, b) = (it.xf.inverse(), it.bounds());
        let (p, q) = (back * Point::new(b.x0, b.y0), back * Point::new(b.x1, b.y1));
        [p.x, p.y, q.x, q.y]
    };
    for id in [picture, text, group] {
        change(&mut s, id, |it| {
            let v = Some(corners(it));
            it.effects.gradient_feather.vector = v;
            it.levels.fill.effects.gradient_feather.vector = v;
            it.levels.stroke.effects.gradient_feather.vector = v;
            it.levels.text.effects.gradient_feather.vector = v;
            if let Content::Graphic(g) = &mut it.content {
                g.transparency.effects.gradient_feather.vector = v;
            }
        });
    }
    s.execute("layout.adjust", &json!({"width": 900, "height": 1000})).unwrap();
    let mut wrong = Vec::new();
    for (name, id) in [("picture", picture), ("text", text), ("group", group)] {
        let it = s.doc().unwrap().doc.item(id).unwrap();
        let want = corners(it);
        let mut levels = vec![("object", &it.effects)];
        if !it.is_group() {
            levels.extend([("fill", &it.levels.fill.effects), ("stroke", &it.levels.stroke.effects)]);
        }
        if it.is_text_frame() {
            levels.push(("text", &it.levels.text.effects));
        }
        if let Some(g) = it.graphic() {
            levels.push(("graphic", &g.transparency.effects));
        }
        for (level, effects) in levels {
            let got = effects.gradient_feather.vector.unwrap();
            if got.iter().zip(want).any(|(a, b)| (a - b).abs() > 1e-6) {
                wrong.push(format!("{name}, {level} level: {got:?}, not {want:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn type_on_a_path_starts_and_ends_at_the_same_part_of_it() {
    let mut s = page();
    let made = s.execute("frame.create", &json!({"rect": [100, 100, 300, 200], "content": "text", "text": "Round", "shape": "ellipse"})).unwrap();
    let id = ItemId(made["id"].as_u64().unwrap());
    let part = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        let it = d.item(id).unwrap();
        let on = it.text_frame().unwrap().options.path.as_ref().unwrap();
        (on.start / it.path.length(), on.end.unwrap() / it.path.length(), it.path.length())
    };
    change(&mut s, id, |it| {
        let path = designcraft_doc::PathType { start: 50.0, end: Some(400.0), ..Default::default() };
        it.text_frame_mut().unwrap().options.path = Some(path);
    });
    let was = part(&s);
    s.execute("layout.adjust", &json!({"width": 400, "height": 600})).unwrap();
    let now = part(&s);
    assert!(now.2 < was.2 - 10.0, "the path got shorter");
    assert!((now.0 - was.0).abs() < 1e-5 && (now.1 - was.1).abs() < 1e-5, "{was:?} became {now:?}");
}

#[test]
fn counts_leave_out_what_did_not_change() {
    // Auto-Size takes the height back after the adjustment: the frame ends as it was.
    let mut s = page();
    let made = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Text"})).unwrap();
    let id = ItemId(made["id"].as_u64().unwrap());
    s.execute("object.textFrameOptions", &json!({"ids": [id.0], "autoSize": "heightOnly", "autoSizeReference": "topLeft"})).unwrap();
    let was = bounds(&s, id);
    let r = s.execute("layout.adjust", &json!({"height": 1000})).unwrap();
    near_rect(bounds(&s, id), was);
    assert_eq!((&r["adjusted"]["moved"], &r["adjusted"]["resized"]), (&json!(0), &json!(0)), "{r}");
    undo(&mut s);

    // Auto-Size leaves a frame that is this little off alone, until the adjustment stretches it.
    change(&mut s, id, |it| {
        let b = it.inner_bounds();
        it.path = shapes::rectangle(Rect::new(b.x0, b.y0, b.x1, b.y1 + 0.005));
    });
    near(bounds(&s, id).y1, was.y1 + 0.005);
    let r = s.execute("layout.adjust", &json!({"height": 1000})).unwrap();
    near_rect(bounds(&s, id), was);
    assert_eq!((&r["adjusted"]["moved"], &r["adjusted"]["resized"]), (&json!(0), &json!(0)), "{r}");
    undo(&mut s);

    // Limits that hold the text at its size.
    let story = made["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 4})).unwrap();
    s.execute("type.char", &json!({"attrs": {"size": 12.0}})).unwrap();
    let r = s.execute("layout.adjust", &json!({"height": 1000, "adjustFontSize": true, "minFontSize": 12, "maxFontSize": 12})).unwrap();
    assert_eq!(r["adjusted"]["scaledText"], 0, "{r}");
}

#[test]
fn an_auto_size_frame_follows_the_margins_and_keeps_the_height_of_its_text() {
    let mut s = page();
    let made = s.execute("frame.create", &json!({"rect": [36, 36, 564, 200], "content": "text", "text": "Text"})).unwrap();
    let id = ItemId(made["id"].as_u64().unwrap());
    s.execute("object.textFrameOptions", &json!({"ids": [id.0], "autoSize": "heightOnly", "autoSizeReference": "topLeft"})).unwrap();
    let was = bounds(&s, id);
    let r = s.execute("layout.adjust", &json!({"width": 700, "height": 1000})).unwrap();
    near_rect(bounds(&s, id), Rect::new(36.0, 36.0, 664.0, was.y1));
    assert_eq!(r["adjusted"]["resized"], 1);
}

#[test]
fn a_picture_across_the_spread_fills_it_when_its_other_page_grows() {
    for page in [3, 2] {
        let mut s = open(json!({"pages": 3, "facingPages": true, "width": 600, "height": 800, "margins": 36}));
        let id = frame_on(&mut s, 1, [0.0, 0.0, 1200.0, 800.0]);
        s.execute("layout.pageSize", &json!({"pages": [page], "width": 700, "adjustLayout": true})).unwrap();
        let spread = s.doc().unwrap().doc.spreads[1].bounds();
        near(bounds(&s, id).x0, spread.x0);
        near(bounds(&s, id).x1, spread.x1);
    }
}

#[test]
fn a_new_bleed_leaves_page_edge_guides_and_frames_on_the_edge() {
    let mut s = page();
    guide(&mut s, "vertical", 0.0);
    let id = frame(&mut s, [0.0, 0.0, 600.0, 100.0]);
    s.execute("layout.adjust", &json!({"bleed": 9})).unwrap();
    near(guides(&s)[0], 0.0);
    near_rect(bounds(&s, id), Rect::new(0.0, 0.0, 600.0, 100.0));
}

#[test]
fn a_full_page_background_stays_full_page_when_margins_start_at_the_edge() {
    let mut s = open(json!({"pages": 1, "facingPages": false, "width": 600, "height": 800, "margins": 0}));
    guide(&mut s, "vertical", 600.0);
    let page = Rect::new(0.0, 0.0, 600.0, 800.0);
    let background = frame(&mut s, [0.0, 0.0, 600.0, 800.0]);
    // On one page edge only, the edge still prefers the margin there.
    let side = frame(&mut s, [0.0, 100.0, 200.0, 300.0]);
    s.execute("layout.marginsAndColumns", &json!({"margins": 36, "adjustLayout": true})).unwrap();
    near_rect(bounds(&s, background), page);
    near(guides(&s)[0], 600.0);
    near(bounds(&s, side).x0, 36.0);
}

/// The page size list gives A4 as 595.276 × 841.89 pt; 210 × 297 mm are 595.27559 × 841.88976 pt.
#[test]
fn a_full_page_background_stays_full_page_on_a_page_size_from_the_list() {
    let mut s = open(json!({"pages": 1, "facingPages": false, "width": 612, "height": 792, "margins": 0}));
    s.execute("layout.pageSize", &json!({"pages": [1], "width": 595.276, "height": 841.89})).unwrap();
    let (w, h) = (210.0 * 72.0 / 25.4, 297.0 * 72.0 / 25.4);
    let background = frame(&mut s, [0.0, 0.0, w, h]);
    guide(&mut s, "vertical", w);
    s.execute("layout.marginsAndColumns", &json!({"margins": 36, "adjustLayout": true})).unwrap();
    let (b, g) = (bounds(&s, background), guides(&s)[0]);
    let off = [b.x0, b.y0, b.x1 - w, b.y1 - h, g - w];
    assert!(off.iter().all(|d| d.abs() < 0.01), "background {b:?}, guide {g}");
}

#[test]
fn a_neighbour_change_leaves_objects_that_only_touch_the_spine() {
    let mut s = open(json!({"pages": 3, "facingPages": true, "width": 600, "height": 800, "margins": 0}));
    let right = frame_on(&mut s, 1, [600.0, 100.0, 900.0, 200.0]);
    let was = bounds(&s, right);
    // Page 2 only.
    let r = s.execute("layout.marginsAndColumns", &json!({"pages": [1], "margins": 72, "adjustLayout": true})).unwrap();
    near_rect(bounds(&s, right), was);
    assert_eq!((&r["adjusted"]["pages"], &r["adjusted"]["moved"], &r["adjusted"]["resized"]), (&json!(1), &json!(0), &json!(0)), "{r}");
}

/// Both ways round: the page a hair wider than the background, and a hair narrower.
#[test]
fn a_background_on_one_page_of_a_spread_stays_off_the_other_page() {
    for off in [0.0004, -0.0004] {
        let mut s = open(json!({"pages": 3, "facingPages": true, "width": 600, "height": 800, "margins": 0}));
        let left = frame_on(&mut s, 1, [0.0, 0.0, 600.0 + off, 800.0]);
        let right = frame_on(&mut s, 1, [600.0 - off, 0.0, 1200.0, 800.0]);
        let was = [left, right].map(|id| bounds(&s, id));
        s.execute("layout.marginsAndColumns", &json!({"margins": 36, "adjustLayout": true})).unwrap();
        near_rect(bounds(&s, left), was[0]);
        near_rect(bounds(&s, right), was[1]);
    }
}

#[test]
fn a_new_page_size_in_parent_options_adjusts_like_the_page_tool() {
    let mut s = open(json!({"pages": 1, "facingPages": false, "width": 600, "height": 800, "margins": 36}));
    let parent = json!({"kind": "parent", "index": 0});
    let made = s.execute("frame.create", &json!({"spread": parent, "rect": [36, 36, 564, 100]})).unwrap();
    let id = ItemId(made["id"].as_u64().unwrap());
    let was = bounds(&s, id);
    let run = |s: &mut Session, params: Value| {
        let r = s.execute("layout.parents.options", &params).unwrap();
        let out = (bounds(s, id), r.get("adjusted").is_some());
        undo(s);
        out
    };
    let wide = Rect::new(36.0, 36.0, 664.0, 100.0);
    assert_eq!(run(&mut s, json!({"parent": "A", "width": 700})), (was, false));
    let (asked, said) = run(&mut s, json!({"parent": "A", "width": 700, "adjustLayout": true}));
    near_rect(asked, wide);
    assert!(said);
    assert_eq!(run(&mut s, json!({"parent": "A", "width": 700, "adjustLayout": false})), (was, false));
    assert_eq!(run(&mut s, json!({"parent": "A", "name": "Other"})), (was, false));
}

#[test]
fn parent_options_refuses_a_bad_adjust_layout_whatever_else_it_is_given() {
    let mut s = page();
    let before = s.doc().unwrap().doc.clone();
    for mut params in [json!({}), json!({"name": "Other"}), json!({"width": 600}), json!({"width": 700})] {
        params["parent"] = json!("A");
        params["adjustLayout"] = json!("yes");
        let said = s.execute("layout.parents.options", &params).unwrap_err().to_string();
        assert!(said.contains("adjustLayout"), "{params}: {said}");
    }
    let after = &s.doc().unwrap().doc;
    assert!(before.parents == after.parents && before.spreads == after.spreads);
}

/// Document Setup runs a parent page's own page rule on the parent's objects, as the Page tool does.
#[test]
fn a_parent_page_with_a_page_rule_follows_it_in_document_setup() {
    let mut s = page();
    s.edit(|d, _| {
        std::sync::Arc::make_mut(&mut d.parents[0]).pages[0].liquid = designcraft_doc::LiquidRule::ReCenter;
        Ok(())
    })
    .unwrap();
    let made = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [36, 36, 564, 100]})).unwrap();
    s.execute("layout.documentSetup", &json!({"width": 700})).unwrap();
    near_rect(bounds(&s, ItemId(made["id"].as_u64().unwrap())), Rect::new(86.0, 36.0, 614.0, 100.0));
}

#[test]
fn content_pasted_into_a_frame_follows_it_in_proportion() {
    let mut s = page();
    let id = frame(&mut s, [100.0, 100.0, 300.0, 200.0]);
    // One object over the whole frame, and a turned one in it.
    let [over, turned] = [[90.0, 90.0, 310.0, 210.0], [180.0, 130.0, 220.0, 150.0]].map(|r| frame(&mut s, r));
    change(&mut s, turned, |it| it.xf = Affine::rotate_about(0.5, (200.0, 140.0)));
    s.edit(|d, _| {
        let items = [over, turned].map(|id| std::sync::Arc::new(d.item(id).unwrap().clone())).to_vec();
        std::sync::Arc::make_mut(&mut d.spreads[0]).items.retain(|it| it.id == id);
        d.item_mut(id).unwrap().content = Content::Group { items };
        Ok(())
    })
    .unwrap();
    let inside = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        let it = d.item(id).unwrap();
        (it.bounds(), [0, 1].map(|i| it.children()[i].bounds_under(it.xf).unwrap()))
    };
    let (frame_was, was) = inside(&s);
    s.execute("layout.adjust", &json!({"width": 900})).unwrap();
    let (frame_now, now) = inside(&s);
    let k = frame_now.width() / frame_was.width();
    assert!(k > 1.1);
    near(frame_now.height(), frame_was.height());
    for (was, now) in was.iter().zip(now) {
        near(now.width(), k * was.width());
        near(now.height(), k * was.height());
        near(now.center().x - frame_now.center().x, k * (was.center().x - frame_was.center().x));
    }
    assert!(now[0].contains_rect(frame_now), "it goes on covering the frame");
}

#[test]
fn mirrored_and_scaled_objects_land_where_a_plain_twin_does() {
    let r = Rect::new(120.0, 100.0, 260.0, 220.0);
    let spaces = [
        Affine::new([-1.0, 0.0, 0.0, 1.0, 40.0, 0.0]),
        Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, 900.0]),
        Affine::new([2.0, 0.0, 0.0, 0.5, 30.0, -10.0]),
        Affine::new([-1.0, 0.0, 0.0, -1.0, 500.0, 500.0]),
    ];
    for xf in spaces {
        let mut s = page();
        let [plain, turned] = [frame(&mut s, [r.x0, r.y0, r.x1, r.y1]), frame(&mut s, [r.x0, r.y0, r.x1, r.y1])];
        for id in [plain, turned] {
            place_image(&mut s, id, (140.0, 120.0), Affine::translate((r.x0, r.y0)));
        }
        change(&mut s, turned, |it| {
            let back = xf.inverse();
            it.path.transform(back);
            it.xf = xf;
            if let Content::Graphic(g) = &mut it.content {
                g.xf = back * g.xf;
            }
        });
        s.execute("layout.adjust", &json!({"width": 900, "height": 700})).unwrap();
        near_rect(bounds(&s, turned), bounds(&s, plain));
        let shown = |id: ItemId| {
            let d = &s.doc().unwrap().doc;
            let it = d.item(id).unwrap();
            (it.xf * it.graphic().unwrap().xf).transform_rect_bbox(Rect::new(0.0, 0.0, 140.0, 120.0))
        };

        near_rect(shown(turned), shown(plain));
    }
}

#[test]
fn a_document_bound_right_to_left_adjusts_each_object_with_its_own_page() {
    let mut s = open(
        json!({"pages": 3, "facingPages": true, "width": 600, "height": 800, "margins": {"top": 36, "bottom": 36, "inside": 50, "outside": 80}}),
    );
    s.execute("layout.documentSetup", &json!({"binding": "rightToLeft", "margins": {"top": 36, "bottom": 36, "inside": 50, "outside": 80}})).unwrap();
    let boxes = |s: &Session| s.doc().unwrap().doc.spreads[1].pages.iter().map(|p| (p.id, p.margin_rect())).collect::<Vec<_>>();
    let old = boxes(&s);
    assert!(old[0].1.x0 > old[1].1.x0, "the first page is the right one");
    let ids: Vec<ItemId> = old.iter().map(|(_, b)| frame_on(&mut s, 1, [b.x0, b.y0, b.x1, b.y1])).collect();
    for (command, params) in [
        ("layout.documentSetup", json!({"width": 700, "adjustLayout": true})),
        ("layout.pageSize", json!({"pages": [2], "width": 700, "adjustLayout": true})),
        ("layout.pageSize", json!({"pages": [3], "width": 700, "adjustLayout": true})),
    ] {
        s.execute(command, &params).unwrap();
        for (id, (page, margins)) in ids.iter().zip(boxes(&s)) {
            assert!(old.iter().any(|(p, _)| *p == page));
            near_rect(bounds(&s, *id), margins);
        }
        undo(&mut s);
    }
}

/// S03: an anchored object keeps its size and its place against its anchor or the page margin.
#[test]
fn anchored_objects_keep_their_offsets() {
    use designcraft_doc::anchored::{AnchorAlign, AnchorRelative};
    use designcraft_doc::{AnchorPosition, AnchoredObject, Shape};
    let mut s = page();
    let made = s.execute("frame.create", &json!({"rect": [36, 36, 564, 500], "content": "text", "text": "Some text"})).unwrap();
    let (host, story) = (ItemId(made["id"].as_u64().unwrap()), StoryId(made["story"].as_u64().unwrap()));
    // Its right edge 12 pt inside the right margin, on the line of its anchor.
    let by_margin = AnchorPosition::Custom {
        x_relative: AnchorRelative::PageMargin,
        y_relative: AnchorRelative::Anchor,
        x_offset: -12.0,
        y_offset: 0.0,
        object_point: 8,
        ref_point: 2,
        keep_within_column: false,
        spine_relative: false,
    };
    let above = AnchorPosition::AboveLine { align: AnchorAlign::Left, space_before: 0.0, space_after: 0.0 };
    s.edit(|d, _| {
        for (at, position) in [(5, by_margin), (0, above)] {
            let it = Item::new(ItemId(d.alloc()), d.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 40.0, 30.0)));
            d.story_mut(story).unwrap().insert_object(at, AnchoredObject::new(it, position));
        }
        Ok(())
    })
    .unwrap();
    // Each object's place on the page, in the order of the text.
    let placed = |s: &Session| {
        let st = s.doc().unwrap();
        let composed = s.cache.get(&st.doc, story, None);
        let xf = st.doc.item(host).unwrap().xf;
        let mut objects: Vec<_> = composed.frames[0].objects.iter().collect();
        objects.sort_by_key(|o| o.index);
        let boxes: Vec<Rect> = objects.iter().map(|o| Rect::from_origin_size(xf * o.origin, o.size)).collect();
        (boxes, st.doc.page(0).unwrap().margin_rect(), st.doc.item(host).unwrap().bounds())
    };
    let options = |s: &Session| s.doc().unwrap().doc.story(story).unwrap().objects.iter().map(|o| o.position.clone()).collect::<Vec<_>>();
    let (was, _, host_was) = placed(&s);
    let positions = options(&s);
    s.execute("layout.documentSetup", &json!({"width": 700, "adjustLayout": true})).unwrap();
    let (now, margins, host_now) = placed(&s);
    assert_eq!((was.len(), now.len()), (2, 2));
    near(host_now.width(), host_was.width() + 100.0);
    near(now[0].x0 - host_now.x0, was[0].x0 - host_was.x0);
    near(now[1].x1, margins.x1 - 12.0);
    for (was, now) in was.iter().zip(&now) {
        near(now.width(), was.width());
        near(now.height(), was.height());
        near(now.y0, was.y0);
    }
    assert_eq!(options(&s), positions);
}

/// Five pages with a parent spread; on every page a frame, one over its right edge, and a page guide.
fn off_fixture(facing: bool) -> Session {
    let mut s = open(json!({"pages": 5, "facingPages": facing, "width": 600, "height": 800, "margins": 36}));
    let doc = s.doc().unwrap().doc.clone();
    let spreads = doc.spreads.iter().enumerate().map(|(i, sp)| (json!(i), sp));
    let parents = doc.parents.iter().enumerate().map(|(i, sp)| (json!({"kind": "parent", "index": i}), sp));
    for (at, sp) in spreads.chain(parents) {
        for (pi, pg) in sp.pages.iter().enumerate() {
            for (x0, x1) in [(100.0, 200.0), (540.0, 612.0)] {
                s.execute("frame.create", &json!({"spread": at, "rect": [pg.x + x0, 100, pg.x + x1, 200]})).unwrap();
            }
            s.execute("guide.add", &json!({"spread": at, "page": pi, "orientation": "vertical", "position": pg.x + 150.0})).unwrap();
        }
    }
    s
}

fn off_commands(s: &Session) -> Vec<(&'static str, Value)> {
    let parent = s.doc().unwrap().doc.parents[0].id.0;
    vec![
        ("layout.pageSize", json!({"pages": [2], "width": 700, "height": 900})),
        ("layout.pageSize", json!({"pages": [3, 2], "width": 450})),
        ("layout.parentPageSize", json!({"parent": parent, "page": 0, "width": 700})),
        ("layout.documentSetup", json!({"width": 700})),
        ("layout.documentSetup", json!({"width": 300, "height": 500})),
        ("layout.documentSetup", json!({"width": 500, "facingPages": false})),
        ("layout.documentSetup", json!({"width": 500, "facingPages": true})),
        ("layout.documentSetup", json!({"width": 700, "startPage": 2})),
        ("layout.documentSetup", json!({"width": 650, "binding": "rightToLeft"})),
        ("layout.documentSetup", json!({"width": 650, "pages": 7, "bleed": 9, "margins": 50})),
        ("layout.marginsAndColumns", json!({"margins": 72, "columns": 3})),
        ("layout.pages.applyParent", json!({"pages": [1, 2], "parent": null})),
    ]
}

/// Rule 25: without an adjustment every object and page guide keeps its size and its distance from its own page.
#[test]
fn off_keeps_every_object_and_guide_at_its_place_on_its_page() {
    type Places = std::collections::BTreeMap<u64, (u64, Rect)>;
    let all = |s: &Session| s.doc().unwrap().doc.clone();
    for facing in [true, false] {
        let commands = off_commands(&off_fixture(facing));
        for (command, params) in commands {
            let mut s = off_fixture(facing);
            let before = all(&s);
            let mut items = Places::new();
            let mut guides = std::collections::BTreeMap::new();
            for sp in before.spreads.iter().chain(&before.parents) {
                for it in &sp.items {
                    let b = it.bounds();
                    let pg = &sp.pages[sp.page_at_x(b.center().x).unwrap()];
                    items.insert(it.id.0, (pg.id.0, b - designcraft_geom::Vec2::new(pg.x, 0.0)));
                }
                for pg in &sp.pages {
                    guides.insert(pg.id.0, pg.guides.iter().map(|g| g.position - pg.x).collect::<Vec<_>>());
                }
            }
            let r = s.execute(command, &params).unwrap();
            assert!(r.get("adjusted").is_none(), "facing {facing}, {command} {params}: {r}");
            let after = all(&s);
            let mut seen = 0;
            for sp in after.spreads.iter().chain(&after.parents) {
                for it in &sp.items {
                    let Some((page, was)) = items.get(&it.id.0) else { continue };
                    let pg = sp
                        .pages
                        .iter()
                        .find(|p| p.id.0 == *page)
                        .unwrap_or_else(|| panic!("facing {facing}, {command} {params}: {:?} left its page", it.id));
                    let now = it.bounds() - designcraft_geom::Vec2::new(pg.x, 0.0);
                    assert!(
                        (now.x0 - was.x0).abs() < 1e-6
                            && (now.x1 - was.x1).abs() < 1e-6
                            && (now.y0 - was.y0).abs() < 1e-6
                            && (now.y1 - was.y1).abs() < 1e-6,
                        "facing {facing}, {command} {params}: {:?} went from {was:?} to {now:?}",
                        it.id
                    );
                    seen += 1;
                }
                for pg in &sp.pages {
                    let Some(was) = guides.get(&pg.id.0) else { continue };
                    assert_eq!(was.len(), pg.guides.len());
                    for (a, g) in was.iter().zip(&pg.guides) {
                        assert!((g.position - pg.x - a).abs() < 1e-6, "facing {facing}, {command} {params}: guide {a} at {}", g.position - pg.x);
                    }
                }
            }
            assert_eq!(seen, items.len(), "facing {facing}, {command} {params}");
        }
    }
}

fn three_pages(margins: f64) -> Session {
    let mut s = open(json!({"pages": 5, "facingPages": true, "width": 600, "height": 800, "margins": margins}));
    s.execute("layout.pages.toSpread", &json!({"page": 4, "spread": 1})).unwrap();
    s.execute("layout.documentSetup", &json!({"bleed": 9})).unwrap();
    assert_eq!(edges_of(&s), [(0.0, 600.0), (600.0, 1200.0), (1200.0, 1800.0)]);
    s
}

fn edges_of(s: &Session) -> Vec<(f64, f64)> {
    s.doc().unwrap().doc.spreads[1].pages.iter().map(|p| (p.x, p.x + p.width)).collect()
}

/// Ruling 3 of review round 1. The bleed on the left puts the centre on the first page.
#[test]
fn a_picture_over_two_of_three_pages_grows_with_the_second() {
    let mut s = three_pages(36.0);
    let id = frame_on(&mut s, 1, [-9.0, 0.0, 1200.0, 800.0]);
    s.execute("layout.pageSize", &json!({"pages": [3], "width": 700, "adjustLayout": true})).unwrap();
    let pages = edges_of(&s);
    near(pages[1].1 - pages[1].0, 700.0);
    near_rect(bounds(&s, id), Rect::new(pages[0].0 - 9.0, 0.0, pages[1].1, 800.0));
}

/// Departure 2: an edge over another page follows that page's lines, not those of the page after it.
#[test]
fn a_picture_over_two_of_three_pages_stays_on_their_edges() {
    let mut s = three_pages(0.0);
    // The left page is wider, so an object from edge to edge is centred on it.
    s.execute("layout.pageSize", &json!({"pages": [2], "width": 800, "adjustLayout": false})).unwrap();
    let pages = edges_of(&s);
    let id = frame_on(&mut s, 1, [pages[0].0, 0.0, pages[1].1, 800.0]);
    let was = bounds(&s, id);
    s.execute("layout.marginsAndColumns", &json!({"margins": 36, "adjustLayout": true})).unwrap();
    near_rect(bounds(&s, id), was);
}

#[test]
fn a_page_an_object_only_touches_doesnt_move_it() {
    let mut s = three_pages(0.0);
    let id = frame_on(&mut s, 1, [-9.0, 0.0, 1200.0, 800.0]);
    let was = bounds(&s, id);
    // Page 4 only.
    let r = s.execute("layout.marginsAndColumns", &json!({"pages": [3], "margins": 36, "adjustLayout": true})).unwrap();
    near_rect(bounds(&s, id), was);
    assert_eq!((&r["adjusted"]["pages"], &r["adjusted"]["resized"]), (&json!(1), &json!(0)), "{r}");
}

/// The tolerance of 0.01 pt at an edge of a page that isn't the object's own.
#[test]
fn a_hair_over_the_page_before_doesnt_count() {
    let mut s = three_pages(0.0);
    // Over pages 3 and 4 and the bleed on the right, so it belongs to page 4.
    let id = frame_on(&mut s, 1, [600.0 - 0.0004, 0.0, 1809.0, 800.0]);
    let was = bounds(&s, id);
    // Page 2 only, which the object doesn't lie over.
    s.execute("layout.marginsAndColumns", &json!({"pages": [1], "margins": 36, "adjustLayout": true})).unwrap();
    near_rect(bounds(&s, id), was);
}

/// The third of four pages has the centre and doesn't change, and neither do the outer ones.
#[test]
fn a_picture_over_four_pages_grows_with_one_between_its_edges() {
    let mut s = open(json!({"pages": 5, "facingPages": true, "width": 600, "height": 800, "margins": 36}));
    s.execute("layout.pages.toSpread", &json!({"page": 4, "spread": 1})).unwrap();
    s.execute("layout.pages.toSpread", &json!({"page": 5, "spread": 1})).unwrap();
    assert_eq!(edges_of(&s).last(), Some(&(1800.0, 2400.0)));
    let id = frame_on(&mut s, 1, [0.0, 0.0, 2400.0, 800.0]);
    // Page 3 is the second of the four.
    s.execute("layout.pageSize", &json!({"pages": [3], "width": 700, "adjustLayout": true})).unwrap();
    let pages = edges_of(&s);
    near(pages[3].1 - pages[0].0, 2500.0);
    near_rect(bounds(&s, id), Rect::new(pages[0].0, 0.0, pages[3].1, 800.0));
}

/// Page sizes are rounded: up to 0.01 pt beside a page edge is on it, more is not.
#[test]
fn an_edge_counts_as_on_the_page_edge_up_to_a_hundredth_of_a_point() {
    for (off, on) in [(0.008, true), (-0.008, true), (0.012, false), (-0.012, false)] {
        let mut s = open(json!({"pages": 1, "facingPages": false, "width": 600, "height": 800, "margins": 0}));
        guide(&mut s, "horizontal", 800.0 + off);
        let id = frame(&mut s, [off, 0.0, 600.0, 800.0]);
        s.execute("layout.marginsAndColumns", &json!({"margins": 36, "adjustLayout": true})).unwrap();
        // On the edge it goes on filling the page; beside it, it keeps to the margin that was there.
        near(bounds(&s, id).x0, if on { off } else { 36.0 + off });
        let went = guides(&s)[0] - (800.0 + off);
        assert_eq!(went.abs() < 1e-6, on || off > 0.0, "{off}: the guide went by {went}");
    }
}

fn spread_of_two(margins: Value) -> Session {
    open(json!({"pages": 3, "facingPages": true, "width": 600, "height": 800, "margins": margins}))
}

fn origins(s: &Session) -> Vec<f64> {
    s.doc().unwrap().doc.spreads[1].pages.iter().map(|p| p.x).collect()
}

#[test]
fn an_object_over_the_spine_goes_with_its_page_when_the_binding_turns() {
    let mut s = spread_of_two(json!(36));
    assert_eq!(origins(&s), [0.0, 600.0]);
    let id = frame_on(&mut s, 1, [100.0, 100.0, 620.0, 200.0]);
    s.execute("layout.documentSetup", &json!({"binding": "rightToLeft", "adjustLayout": true})).unwrap();
    assert_eq!(origins(&s), [600.0, 0.0], "the two pages change places");
    near_rect(bounds(&s, id), Rect::new(700.0, 100.0, 1220.0, 200.0));
}

#[test]
fn an_edge_on_a_spine_guide_stays_with_its_page_when_the_binding_turns() {
    let mut s = spread_of_two(json!({"top": 36, "bottom": 36, "inside": 50, "outside": 80}));
    s.execute("guide.add", &json!({"spread": 1, "orientation": "vertical", "position": 600, "spreadGuide": true})).unwrap();
    let id = frame_on(&mut s, 1, [300.0, 100.0, 600.0, 200.0]);
    s.execute("layout.documentSetup", &json!({"binding": "rightToLeft", "adjustLayout": true})).unwrap();
    assert_eq!(origins(&s), [600.0, 0.0]);
    let b = bounds(&s, id);
    assert!(b.x0 > 600.0 && b.x1 < 1200.0 + 1e-6, "the object left its page: {b:?}");
}

/// The same change of places for pictures over the whole spread, with and without bleed.
#[test]
fn a_picture_over_the_spread_goes_on_filling_it_when_the_binding_turns() {
    let mut s = spread_of_two(json!({"top": 36, "bottom": 36, "inside": 50, "outside": 80}));
    s.execute("layout.documentSetup", &json!({"bleed": [9, 9, 0, 9]})).unwrap();
    let rects = [[0.0, 0.0, 1200.0, 800.0], [-9.0, -9.0, 1209.0, 809.0]];
    let ids = rects.map(|r| frame_on(&mut s, 1, r));
    s.execute("layout.documentSetup", &json!({"binding": "rightToLeft", "adjustLayout": true})).unwrap();
    assert_eq!(origins(&s), [600.0, 0.0]);
    for (id, r) in ids.into_iter().zip(rects) {
        near_rect(bounds(&s, id), Rect::new(r[0], r[1], r[2], r[3]));
    }
}

/// Document Setup splits facing pages: a picture over both, bleed and all, fills the page it goes with.
#[test]
fn a_picture_over_the_spread_fills_its_page_when_the_pages_part() {
    let mut s = spread_of_two(json!(36));
    s.execute("layout.documentSetup", &json!({"bleed": 9})).unwrap();
    let id = frame_on(&mut s, 1, [-9.0, -9.0, 1209.0, 809.0]);
    s.execute("layout.documentSetup", &json!({"facingPages": false, "adjustLayout": true})).unwrap();
    let on = s.doc().unwrap().doc.spreads.iter().find(|sp| sp.items.iter().any(|it| it.id == id)).unwrap().clone();
    assert_eq!(on.pages.len(), 1);
    near_rect(bounds(&s, id), Rect::new(on.pages[0].x - 9.0, -9.0, on.pages[0].x + 609.0, 809.0));
}

/// Runs of 2 to 4 pages, split after each page or not at all, in the same order or the other one,
/// with and without a page that joins the last part. In each run another page is so wide that it has
/// the centre, so the object goes with every part in turn.
#[test]
fn a_picture_over_a_run_of_pages_fills_the_part_its_page_is_in() {
    const INSIDE: f64 = 4.0;
    const OUTSIDE: f64 = 9.0;
    for (n, own) in (2..=4usize).flat_map(|n| (0..n).map(move |own| (n, own))) {
        let mut s = open(json!({"pages": n + 1, "facingPages": true, "width": 600, "height": 800, "margins": 36}));
        s.edit(|d, _| {
            d.settings.bleed = [0.0, 0.0, INSIDE, OUTSIDE];
            let mut pages: Vec<Page> = d.spreads.iter().flat_map(|sp| sp.pages.iter().cloned()).collect();
            for (i, p) in pages.iter_mut().enumerate() {
                p.width = if i == own { 1000.0 } else { 300.0 + 10.0 * i as f64 };
            }
            let extra = side_by_side(&d.spreads[0], pages.split_off(n));
            d.spreads = vec![Arc::new(side_by_side(&d.spreads[0], pages)), Arc::new(extra)];
            Ok(())
        })
        .unwrap();
        let run: Vec<PageId> = s.doc().unwrap().doc.spreads[0].pages.iter().map(|p| p.id).collect();
        let end = s.doc().unwrap().doc.spreads[0].bounds().x1;
        // Into the bleed or not, on the line or a hair inside it.
        let objects = [(false, 0.0), (false, 0.008), (true, 0.0), (true, 0.008)].map(|(bleeds, off)| {
            let by = if bleeds { OUTSIDE } else { 0.0 };
            (bleeds, off, frame_on(&mut s, 0, [off - by, 0.0, end + by - off, 800.0]))
        });
        for case in 0..n * 4 {
            let (cut, turned, joined) = (case / 4 + 1, case & 1 != 0, case & 2 != 0);
            if cut == n && !turned {
                // Whole and in order: nothing happened to the run.
                continue;
            }
            let mut d = (*s.doc().unwrap().doc).clone();
            let before = LayoutSnapshot::take(&d);
            let (whole, extra) = (d.spreads[0].clone(), d.spreads[1].pages.clone());
            let mut parts: Vec<Vec<Page>> = vec![whole.pages[..cut].to_vec()];
            if cut < n {
                parts.push(whole.pages[cut..].to_vec());
            }
            if joined {
                parts.last_mut().unwrap().extend(extra);
            } else {
                parts.push(extra);
            }
            d.spreads.clear();
            for mut part in parts {
                if turned {
                    part.reverse();
                }
                let mut sp = side_by_side(&whole, part);
                if sp.pages.iter().any(|p| p.id == run[own]) {
                    sp.items = whole.items.clone();
                }
                d.spreads.push(Arc::new(sp));
            }
            adjust_layout("test", &mut d, &before, &AdjustOptions::default()).unwrap();
            let sp = d.spreads.iter().find(|sp| sp.pages.iter().any(|p| p.id == run[own])).unwrap();
            let kept: Vec<usize> = (0..sp.pages.len()).filter(|&i| run.contains(&sp.pages[i].id)).collect();
            let (first, last) = (kept[0], kept[kept.len() - 1]);
            for (bleeds, off, id) in objects {
                let low = if !bleeds || first > 0 {
                    0.0
                } else if sp.pages.len() > 1 {
                    OUTSIDE
                } else {
                    INSIDE
                };
                let high = if bleeds && last == sp.pages.len() - 1 { OUTSIDE } else { 0.0 };
                let lo = sp.pages[first].x - low + off;
                let hi = sp.pages[last].x + sp.pages[last].width + high - off;
                let b = d.item(id).unwrap().bounds();
                assert!(
                    (b.x0 - lo).abs() < 1e-6 && (b.x1 - hi).abs() < 1e-6,
                    "{n} pages, the object's {own}, split after {cut}, turned {turned}, joined {joined}, bleeds {bleeds}, {off} off: {b:?}, not {lo}..{hi}"
                );
            }
        }
    }
}

/// A spread like `sp` of `pages` from left to right, without objects. The first page is a left one,
/// unless it is alone.
fn side_by_side(sp: &Spread, mut pages: Vec<Page>) -> Spread {
    let (alone, mut x) = (pages.len() == 1, 0.0);
    for (i, p) in pages.iter_mut().enumerate() {
        p.side = if i == 0 && !alone { PageSide::Left } else { PageSide::Right };
        p.move_to(x);
        x += p.width;
    }
    Spread { pages, items: Default::default(), ..sp.clone() }
}

/// An imported spread can keep a gap between its pages; a resize closes it. The stroke reaches the
/// page, so the object isn't on the pasteboard.
#[test]
fn an_object_beside_its_page_in_a_gap_keeps_its_size() {
    let mut s = spread_of_two(json!(36));
    s.edit(|d, _| {
        std::sync::Arc::make_mut(&mut d.spreads[1]).pages[1].move_to(660.0);
        Ok(())
    })
    .unwrap();
    let id = frame_on(&mut s, 1, [602.0, 100.0, 625.0, 200.0]);
    change(&mut s, id, |it| it.stroke = designcraft_doc::Stroke { weight: 8.0, ..Default::default() });
    s.execute("layout.pageSize", &json!({"pages": [3], "height": 900, "adjustLayout": true})).unwrap();
    assert_eq!(origins(&s), [0.0, 600.0], "the resize closes the gap");
    near_rect(bounds(&s, id), Rect::new(602.0, 100.0, 625.0, 200.0));
}

/// Rules 24 and 26: the page rule moves the objects of its page, and the other page doesn't change.
#[test]
fn a_page_rule_beside_an_objects_page_counts_the_same_on_either_side() {
    for (resized, rect) in [(3, [100.0, 100.0, 900.0, 200.0]), (2, [300.0, 100.0, 1100.0, 200.0])] {
        let mut s = spread_of_two(json!(36));
        s.execute("liquid.pageRule", &json!({"rule": "reCenter", "pages": [resized]})).unwrap();
        let id = frame_on(&mut s, 1, rect);
        let was = bounds(&s, id);
        s.execute("layout.pageSize", &json!({"pages": [resized], "width": 700})).unwrap();
        let is = bounds(&s, id);
        assert!((is.x0 - was.x0).abs() < 1e-6 && (is.x1 - was.x1).abs() < 1e-6, "page {resized} resized: {was:?} became {is:?}");
    }
}

/// The spread and the left edge of the document's page `index`.
fn page_place(s: &Session, index: usize) -> (usize, f64) {
    let d = &s.doc().unwrap().doc;
    (d.page_loc(index).unwrap().0, d.page(index).unwrap().x)
}

/// Rule 21 on the page, on the pasteboard and in a gap, whether the pages change size, places or
/// spreads, and whether the object is locked too.
#[test]
fn a_hidden_object_goes_exactly_as_far_as_its_page() {
    // Each with its page, on a spread of 600 pt pages at 0 and 660.
    let objects = [
        (1, [-60.0, 100.0, -5.0, 160.0]),
        (1, [100.0, -70.0, 200.0, -10.0]),
        (1, [100.0, 100.0, 200.0, 200.0]),
        (1, [605.0, 300.0, 622.0, 360.0]),
        (2, [638.0, 300.0, 655.0, 360.0]),
        (2, [700.0, 100.0, 800.0, 200.0]),
        (2, [1265.0, 100.0, 1300.0, 160.0]),
    ];
    let changes = [
        ("layout.documentSetup", json!({"binding": "rightToLeft", "width": 450, "adjustLayout": true})),
        ("layout.documentSetup", json!({"binding": "rightToLeft", "width": 900, "adjustLayout": true})),
        ("layout.documentSetup", json!({"facingPages": false, "width": 450, "adjustLayout": true})),
        ("layout.documentSetup", json!({"width": 900, "adjustLayout": true})),
        ("layout.adjust", json!({"width": 450})),
        ("layout.pageSize", json!({"pages": [2], "width": 450, "adjustLayout": true})),
        ("layout.pageSize", json!({"pages": [2, 3], "width": 750, "adjustLayout": true})),
    ];
    for case in 0..8 {
        let (by_layer, locked, ignore_locks) = (case & 1 != 0, case & 2 != 0, case & 4 != 0);
        let mut s = spread_of_two(json!(36));
        s.edit(|d, _| {
            std::sync::Arc::make_mut(&mut d.spreads[1]).pages[1].move_to(660.0);
            Ok(())
        })
        .unwrap();
        let ids = objects.map(|(_, rect)| frame_on(&mut s, 1, rect));
        let layer = LayerId(s.execute("layer.new", &json!({"name": "Notes"})).unwrap()["id"].as_u64().unwrap());
        for id in ids {
            change(&mut s, id, |it| {
                it.locked = locked;
                if by_layer { it.layer = layer } else { it.hidden = true }
            });
        }
        s.execute("layer.set", &json!({"id": layer.0, "visible": false})).unwrap();
        for (cmd, params) in &changes {
            let mut params = params.clone();
            if *cmd != "layout.pageSize" {
                params["adjustLockedContent"] = json!(ignore_locks);
            }
            let params = &params;
            let was = objects.map(|(page, _)| page_place(&s, page).1);
            let from = ids.map(|id| bounds(&s, id));
            s.execute(cmd, params).unwrap();
            assert_ne!(page_place(&s, 2).1, 660.0, "{cmd} {params} leaves the page where it was");
            for (k, id) in ids.into_iter().enumerate() {
                let (spread, x) = page_place(&s, objects[k].0);
                let on = s.doc().unwrap().doc.spreads.iter().position(|sp| sp.items.iter().any(|it| it.id == id));
                let (want, got) = (from[k] + Vec2::new(x - was[k], 0.0), bounds(&s, id));
                assert!(
                    on == Some(spread)
                        && (got.x0 - want.x0).abs() + (got.x1 - want.x1).abs() + (got.y0 - want.y0).abs() + (got.y1 - want.y1).abs() < 1e-6,
                    "{cmd} {params}, by layer {by_layer}, locked {locked}, locks ignored {ignore_locks}: object {k} went from {:?} to {got:?} on spread {on:?}, its page took it to {want:?} on {spread}",
                    from[k]
                );
            }
            undo(&mut s);
        }
    }
}

/// An imported spread can keep a gap between its pages: what fits in it stays there.
#[test]
fn a_pasteboard_object_clears_a_page_into_the_gap_beside_it() {
    let pages = [Rect::new(-9.0, -9.0, 609.0, 809.0), Rect::new(651.0, -9.0, 1269.0, 809.0)];
    assert_eq!(clear_of(Rect::new(605.0, 100.0, 615.0, 200.0), &pages), Vec2::new(4.0, 0.0));
    let wide = Rect::new(605.0, 100.0, 655.0, 200.0);
    let by = clear_of(wide, &pages);
    assert!(by != Vec2::ZERO && pages.iter().all(|page| !overlaps(wide + by, *page)), "too wide for the gap: {by:?}");
}
