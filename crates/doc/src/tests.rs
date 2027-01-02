use designcraft_geom::Rect;

use super::*;
use crate::build::NewDocument;

fn doc() -> Document {
    Document::new(&NewDocument { pages: 2, ..Default::default() })
}

#[test]
fn threading_moves_frames_and_text() {
    let mut d = doc();
    let lid = d.default_layer();
    let (a, sa) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "first", ParaFormat::default()).unwrap();
    let (b, sb) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(110.0, 10.0, 200.0, 100.0), lid, "second", ParaFormat::default()).unwrap();
    d.thread(a, b).unwrap();
    d.check().unwrap();
    assert!(d.story(sb).is_none());
    let st = d.story(sa).unwrap();
    assert_eq!(st.text, "first\nsecond");
    assert_eq!(st.frames, vec![a, b]);
    assert_eq!(d.next_frame(a), Some(b));
    assert_eq!(d.prev_frame(b), Some(a));
    d.unthread_after(a).unwrap();
    d.check().unwrap();
    assert_eq!(d.story(sa).unwrap().frames, vec![a]);
    assert_ne!(d.item(b).unwrap().text_frame().unwrap().story, sa);
}

#[test]
fn thread_to_empty_frame_converts_it() {
    let mut d = doc();
    let lid = d.default_layer();
    let (a, sa) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "x", ParaFormat::default()).unwrap();
    let id = ItemId(d.alloc());
    let it = Item::new(id, lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 200.0, 50.0, 300.0)));
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    d.thread(a, id).unwrap();
    assert!(d.item(id).unwrap().is_text_frame());
    assert_eq!(d.story(sa).unwrap().frames, vec![a, id]);
    d.check().unwrap();
    assert!(d.thread(a, a).is_err());
}

#[test]
fn threading_merges_tables_notes_and_endnotes() {
    let mut d = doc();
    let lid = d.default_layer();
    let (a, sa) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "first", ParaFormat::default()).unwrap();
    let (b, sb) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(110.0, 10.0, 200.0, 100.0), lid, "second", ParaFormat::default()).unwrap();
    for (sid, note) in [(sa, "Note A"), (sb, "Note B")] {
        let st = d.story_mut(sid).unwrap();
        st.insert_note(3, note, ParaFormat::default());
        // Both stories hold a table with id 1.
        let n = st.len();
        st.insert_table(n, crate::table::Table::new(1, 2, 2, 0, 0, 80.0));
    }
    let st = d.story_mut(sb).unwrap();
    st.insert_endnote(2, "End B", ParaFormat::default());
    st.insert(1, &crate::NOTE_MARK.to_string());
    d.thread(a, b).unwrap();
    d.check().unwrap();
    let st = d.story(sa).unwrap();
    assert!(d.story(sb).is_none());
    assert_eq!(st.tables.len(), 2);
    assert_eq!(st.notes.len(), 2);
    assert_eq!(st.notes[1].text.text, "Note B");
    assert_eq!(st.endnotes.len(), 1);
    assert_eq!(st.endnotes[0].text.text, "End B");
    assert_eq!(st.editorial.len(), 1);
}

#[test]
fn empty_frame_threaded_before_a_story_joins_it_at_the_front() {
    let mut d = doc();
    let lid = d.default_layer();
    let (a, sa) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "", ParaFormat::default()).unwrap();
    let (b, sb) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(110.0, 10.0, 200.0, 100.0), lid, "Hello", ParaFormat::default()).unwrap();
    d.thread_keeping_story(a, b).unwrap();
    d.check().unwrap();
    assert!(d.story(sa).is_none());
    let st = d.story(sb).unwrap();
    assert_eq!(st.frames, vec![a, b]);
    assert_eq!(st.text, "Hello");
}

#[test]
fn empty_story_takes_the_threaded_text_without_a_blank_paragraph() {
    let mut d = doc();
    let lid = d.default_layer();
    let (a, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "", ParaFormat::default()).unwrap();
    let (a2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 110.0, 100.0, 200.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(a, a2).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(110.0, 10.0, 200.0, 100.0), lid, "Hello", ParaFormat::default()).unwrap();
    d.thread(a2, b).unwrap();
    d.check().unwrap();
    let st = d.story(d.item(a).unwrap().text_frame().unwrap().story).unwrap();
    assert_eq!(st.frames, vec![a, a2, b]);
    assert_eq!(st.text, "Hello");
}

#[test]
fn threading_from_an_empty_frame_makes_it_a_text_frame() {
    let mut d = doc();
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let it = Item::new(id, lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 200.0, 50.0, 300.0)));
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(110.0, 10.0, 200.0, 100.0), lid, "Hello", ParaFormat::default()).unwrap();
    d.thread(id, b).unwrap();
    d.check().unwrap();
    let st = d.story(d.item(id).unwrap().text_frame().unwrap().story).unwrap();
    assert_eq!(st.frames, vec![id, b]);
    assert_eq!(st.text, "Hello");
}

#[test]
fn removing_a_frame_from_its_thread_keeps_the_text_in_the_others() {
    let mut d = doc();
    let lid = d.default_layer();
    let (a, sa) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "words", ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(110.0, 10.0, 200.0, 100.0), lid, "", ParaFormat::default()).unwrap();
    let (c, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(210.0, 10.0, 300.0, 100.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(a, b).unwrap();
    d.thread(b, c).unwrap();
    d.remove_from_thread(b).unwrap();
    d.check().unwrap();
    assert_eq!(d.story(sa).unwrap().frames, vec![a, c]);
    assert_eq!(d.story(sa).unwrap().text, "words");
    let own = d.item(b).unwrap().text_frame().unwrap().story;
    assert_ne!(own, sa);
    assert!(d.story(own).unwrap().text.is_empty());
    // A frame alone in its story has no thread to leave.
    assert!(d.remove_from_thread(b).is_err());
}

#[test]
fn a_frame_removed_from_a_vertical_thread_stays_vertical() {
    let mut d = doc();
    let lid = d.default_layer();
    let (a, sa) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "縦書き", ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(110.0, 10.0, 200.0, 100.0), lid, "", ParaFormat::default()).unwrap();
    d.story_mut(sa).unwrap().vertical = true;
    d.thread(a, b).unwrap();
    d.remove_from_thread(b).unwrap();
    d.check().unwrap();
    assert!(d.frame_vertical(d.item(a).unwrap()));
    assert!(d.frame_vertical(d.item(b).unwrap()), "the removed frame keeps the story's direction");
}

#[test]
fn frames_of_a_frame_grid_stay_frame_grids_through_threading() {
    let mut d = doc();
    let lid = d.default_layer();
    let r = |x: f64| Rect::new(x, 10.0, x + 50.0, 100.0);
    let grid = Some(crate::FrameGrid { size: 10.0, ..Default::default() });
    let story_of = |d: &Document, f: ItemId| d.story(d.item(f).unwrap().text_frame().unwrap().story).unwrap().frame_grid;
    let (a, sa) = d.add_text_frame(SpreadRef::Doc(0), r(0.0), lid, "原稿用紙", ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), r(60.0), lid, "", ParaFormat::default()).unwrap();
    let (c, _) = d.add_text_frame(SpreadRef::Doc(0), r(120.0), lid, "", ParaFormat::default()).unwrap();
    d.story_mut(sa).unwrap().frame_grid = grid;
    // Threaded on, a plain frame takes the story's grid.
    d.thread(a, b).unwrap();
    d.thread(b, c).unwrap();
    assert_eq!(story_of(&d, b), grid);
    // Taken out or cut off, frames keep it.
    d.remove_from_thread(b).unwrap();
    assert_eq!(story_of(&d, b), grid, "removed from the thread");
    d.unthread_after(a).unwrap();
    assert_eq!(story_of(&d, c), grid, "after the break");
    d.check().unwrap();
}

#[test]
fn a_frame_removed_from_a_right_to_left_thread_keeps_its_column_order() {
    let mut d = doc();
    let lid = d.default_layer();
    let (a, sa) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "نص", ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(110.0, 10.0, 200.0, 100.0), lid, "", ParaFormat::default()).unwrap();
    d.story_mut(sa).unwrap().direction = crate::TextDirection::RightToLeft;
    d.thread(a, b).unwrap();
    d.remove_from_thread(b).unwrap();
    d.check().unwrap();
    let own = d.item(b).unwrap().text_frame().unwrap().story;
    assert_eq!(d.story(own).unwrap().direction, crate::TextDirection::RightToLeft);
}

#[test]
fn frames_keep_their_story_direction_through_threading() {
    let mut d = doc();
    let lid = d.default_layer();
    let r = |x: f64| Rect::new(x, 10.0, x + 50.0, 100.0);
    let vertical = |d: &Document, f: ItemId| d.item(f).is_some_and(|i| d.frame_vertical(i));
    let (a, sa) = d.add_text_frame(SpreadRef::Doc(0), r(0.0), lid, "縦", ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), r(60.0), lid, "", ParaFormat::default()).unwrap();
    d.story_mut(sa).unwrap().vertical = true;
    // A horizontal frame threaded onto a vertical story turns vertical.
    d.thread(a, b).unwrap();
    assert!(vertical(&d, a) && vertical(&d, b));
    // Threading the vertical story's second frame after a horizontal frame: it turns horizontal,
    // and the frame left before it stays vertical.
    let (h, _) = d.add_text_frame(SpreadRef::Doc(0), r(120.0), lid, "横", ParaFormat::default()).unwrap();
    d.thread(h, b).unwrap();
    assert!(vertical(&d, a) && !vertical(&d, b) && !vertical(&d, h));
    // Breaking a vertical thread leaves the frames after the break vertical.
    let (c, _) = d.add_text_frame(SpreadRef::Doc(0), r(180.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(a, c).unwrap();
    d.unthread_after(a).unwrap();
    assert!(vertical(&d, a) && vertical(&d, c));
    assert_ne!(d.item(c).unwrap().text_frame().unwrap().story, sa);
    d.check().unwrap();
}

#[test]
fn frames_keep_their_column_direction_through_threading() {
    use crate::TextDirection::{LeftToRight, RightToLeft};
    let mut d = doc();
    let lid = d.default_layer();
    let r = |x: f64| Rect::new(x, 10.0, x + 50.0, 100.0);
    let direction = |d: &Document, f: ItemId| d.story(d.item(f).unwrap().text_frame().unwrap().story).unwrap().direction;
    let (a, sa) = d.add_text_frame(SpreadRef::Doc(0), r(0.0), lid, "نص", ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), r(60.0), lid, "", ParaFormat::default()).unwrap();
    d.story_mut(sa).unwrap().direction = RightToLeft;
    d.thread(a, b).unwrap();
    assert_eq!((direction(&d, a), direction(&d, b)), (RightToLeft, RightToLeft));
    // Threading the right-to-left story's second frame after a left-to-right frame: the frame
    // left before it stays right to left.
    let (h, _) = d.add_text_frame(SpreadRef::Doc(0), r(120.0), lid, "abc", ParaFormat::default()).unwrap();
    d.thread(h, b).unwrap();
    assert_eq!((direction(&d, a), direction(&d, b), direction(&d, h)), (RightToLeft, LeftToRight, LeftToRight));
    // Breaking a right-to-left thread leaves the frames after the break right to left.
    let (c, _) = d.add_text_frame(SpreadRef::Doc(0), r(180.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(a, c).unwrap();
    d.unthread_after(a).unwrap();
    assert_ne!(d.item(c).unwrap().text_frame().unwrap().story, sa);
    assert_eq!((direction(&d, a), direction(&d, c)), (RightToLeft, RightToLeft));
    d.check().unwrap();
}

#[test]
fn removing_last_frame_deletes_story() {
    let mut d = doc();
    let lid = d.default_layer();
    let (a, sa) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "x", ParaFormat::default()).unwrap();
    d.remove_item(a).unwrap();
    assert!(d.story(sa).is_none());
    d.check().unwrap();
}

#[test]
fn hit_testing_respects_layers() {
    let mut d = doc();
    let lid = d.default_layer();
    let (a, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "x", ParaFormat::default()).unwrap();
    assert_eq!(d.hit_item(0, designcraft_geom::Point::new(50.0, 50.0), 2.0), Some(a));
    assert_eq!(d.hit_item(0, designcraft_geom::Point::new(300.0, 300.0), 2.0), None);
    d.layer_mut(lid).unwrap().locked = true;
    assert_eq!(d.hit_item(0, designcraft_geom::Point::new(50.0, 50.0), 2.0), None);
}

/// Two stacked rectangles with no fill and no content type draw a double border: a selection
/// click inside the front one reaches the one behind, while typing or placing into it still finds
/// it by its area. A filled shape and an empty graphic frame stay picked across their area.
#[test]
fn a_selection_click_passes_through_an_empty_unfilled_frame() {
    use designcraft_geom::Point;
    let mut d = doc();
    let lid = d.default_layer();
    let rect = |d: &mut Document, r: Rect| {
        let id = ItemId(d.alloc());
        d.insert_item(SpreadRef::Doc(0), Item::new(id, lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(r)), None).unwrap()
    };
    let back = rect(&mut d, Rect::new(10.0, 10.0, 200.0, 200.0));
    let front = rect(&mut d, Rect::new(30.0, 30.0, 180.0, 180.0));
    let sr = SpreadRef::Doc(0);
    let pick = |d: &Document, p| d.pick_stack(sr, p, 2.0, &[]).next();
    let inside = Point::new(100.0, 100.0);
    assert_eq!(pick(&d, inside), None, "inside both, away from their edges, nothing is picked");
    assert_eq!(pick(&d, Point::new(11.0, 100.0)), Some(back), "near the back one's edge");
    assert_eq!(pick(&d, Point::new(31.0, 100.0)), Some(front), "near the front one's edge");
    assert_eq!(d.hit_stack(sr, inside, 2.0).next(), Some(front), "putting something in finds the front one");
    assert_eq!(d.pick_stack(sr, inside, 2.0, &[front]).next(), Some(front), "a selected one is picked by its area");

    d.item_mut(back).unwrap().fill = Fill::swatch("[Black]");
    assert_eq!(pick(&d, inside), Some(back), "through the front one to the filled one behind");
    d.item_mut(front).unwrap().object_style = BASIC_GRAPHICS_FRAME.into();
    assert!(d.item(front).unwrap().is_empty_graphic_frame());
    assert_eq!(pick(&d, inside), Some(front), "an empty graphic frame is picked by its area");

    // A frame the file typed as a graphic frame is one, whatever its object style.
    d.item_mut(front).unwrap().object_style = NO_OBJECT_STYLE.into();
    assert_eq!(pick(&d, inside), Some(back));
    d.item_mut(front).unwrap().graphic_type = true;
    assert_eq!(pick(&d, inside), Some(front), "an empty frame typed as graphic is picked by its area");
}

#[test]
fn parent_hit_testing_respects_layers() {
    let mut d = doc();
    let lid = d.default_layer();
    let (a, _) = d.add_text_frame(SpreadRef::Parent(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "x", ParaFormat::default()).unwrap();
    let at = designcraft_geom::Point::new(50.0, 50.0);
    assert_eq!(d.hit_parent_item(SpreadRef::Parent(0), at, 2.0), Some(a));
    d.layer_mut(lid).unwrap().visible = false;
    assert_eq!(d.hit_parent_item(SpreadRef::Parent(0), at, 2.0), None);
    d.layer_mut(lid).unwrap().visible = true;
    d.layer_mut(lid).unwrap().locked = true;
    assert_eq!(d.hit_parent_item(SpreadRef::Parent(0), at, 2.0), None);
}

#[test]
fn page_numbers_saturate_at_the_largest_start() {
    // A start number from a file or an old command: page 2 overflowed (a panic in debug builds).
    let mut d = crate::Document::new(&crate::build::NewDocument { pages: 3, facing_pages: false, ..Default::default() });
    d.sections = vec![crate::Section {
        start: 0,
        start_number: Some(u32::MAX),
        style: Default::default(),
        prefix: String::new(),
        marker: String::new(),
        include_prefix: false,
        layout: None,
    }];
    assert_eq!((0..3).map(|i| d.page_number(i)).collect::<Vec<_>>(), [u32::MAX; 3]);
    d.sections.push(crate::Section { start: 2, start_number: None, ..d.sections[0].clone() });
    assert_eq!(d.page_number(2), u32::MAX, "a section continuing it saturates too");
}

#[test]
fn page_names_follow_sections() {
    let mut d = Document::new(&NewDocument { pages: 6, ..Default::default() });
    assert_eq!(d.page_name(0), "1");
    d.sections.push(Section {
        start: 2,
        start_number: Some(1),
        style: NumberStyle::LowerRoman,
        prefix: "A-".into(),
        marker: String::new(),
        layout: None,
        include_prefix: true,
    });
    assert_eq!(d.page_name(1), "2");
    assert_eq!(d.page_name(2), "A-i");
    assert_eq!(d.page_name(4), "A-iii");
    // A section that continues numbering.
    d.sections.push(Section {
        start: 5,
        start_number: None,
        style: NumberStyle::Arabic,
        prefix: String::new(),
        layout: None,
        marker: String::new(),
        include_prefix: false,
    });
    assert_eq!(d.page_name(5), "4");
}

/// A section restarting at 1 on page 2 leaves two odd (right) pages in a row; each gets its own
/// spread instead of sharing one with the odd page on the left.
#[test]
fn consecutive_right_pages_get_separate_spreads() {
    let mut d = Document::new(&NewDocument { pages: 4, ..Default::default() });
    d.sections.push(Section {
        start: 1,
        start_number: Some(1),
        style: NumberStyle::Arabic,
        layout: None,
        prefix: String::new(),
        marker: String::new(),
        include_prefix: false,
    });
    d.repaginate();
    let sides: Vec<Vec<PageSide>> = d.spreads.iter().map(|s| s.pages.iter().map(|p| p.side).collect()).collect();
    assert_eq!(sides, vec![vec![PageSide::Right], vec![PageSide::Right], vec![PageSide::Left, PageSide::Right]]);
    let flat: Vec<PageSide> = sides.into_iter().flatten().collect();
    for (i, side) in flat.iter().enumerate() {
        assert_eq!(*side == PageSide::Right, d.page_number(i) % 2 == 1, "page {i}");
    }
    d.check().unwrap();
}

#[test]
fn hostile_section_start_numbers_saturate() {
    let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
    let first = d.sections.iter_mut().find(|s| s.start == 0).unwrap();
    first.start_number = Some(u32::MAX);
    let continuing = Section { start: 2, start_number: None, ..first.clone() };
    d.sections.push(continuing);
    assert_eq!(d.page_number(1), u32::MAX);
    assert_eq!(d.page_number(2), u32::MAX);
    assert_eq!(d.page_name(2), u32::MAX.to_string());
}

#[test]
fn document_serde_roundtrip() {
    let mut d = doc();
    let lid = d.default_layer();
    d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "héllo\nworld", ParaFormat::default()).unwrap();
    let s = serde_json::to_string(&d).unwrap();
    let back: Document = serde_json::from_str(&s).unwrap();
    assert_eq!(d, back);
    back.check().unwrap();
}

/// A file can set `next_id` to `u64::MAX`; the next allocated id then overflowed (IDML export
/// adds to it too). Such a document is rejected when it is checked on load.
#[test]
fn next_id_near_the_top_is_rejected() {
    let mut d = Document::new(&crate::build::NewDocument::default());
    d.check().unwrap();
    d.next_id = u64::MAX;
    assert!(d.check().is_err());
    d.next_id = crate::MAX_NEXT_ID;
    d.check().unwrap();
}

/// A placed PDF saved before its crop choice was stored loads with the crop box (the whole page),
/// and that default isn't written out.
#[test]
fn placed_pdf_without_a_crop_choice_loads_with_the_crop_box() {
    let a: Asset = serde_json::from_str(r#"{"id": 7, "name": "a.pdf", "mime": "application/pdf", "page": 1}"#).unwrap();
    assert_eq!((a.pdf_crop, a.pdf_box, a.shown_box()), (PdfCrop::Crop, None, None));
    let json = serde_json::to_string(&a).unwrap();
    assert!(!json.contains("pdfCrop") && !json.contains("pdfBox"), "{json}");
    let trim = Asset { pdf_crop: PdfCrop::Trim, pdf_box: Some([0.1, 0.1, 0.9, 0.9]), ..a };
    let back: Asset = serde_json::from_str(&serde_json::to_string(&trim).unwrap()).unwrap();
    assert_eq!((back.pdf_crop, back.shown_box()), (PdfCrop::Trim, Some([0.1, 0.1, 0.9, 0.9])));
    // A box with no area shows the whole page.
    assert_eq!(Asset { pdf_box: Some([0.5, 0.5, 0.5, 0.9]), ..back }.shown_box(), None);
}

/// One stack for every pick, on document and parent spreads alike: front to back as drawn (by
/// layer, then stacking order), without hidden items or items on hidden or locked layers. Parent
/// spreads also skip locked items, as their picks always have.
#[test]
fn the_hit_stack_is_the_drawn_order_of_pickable_items() {
    for sr in [SpreadRef::Doc(0), SpreadRef::Parent(0)] {
        let mut d = doc();
        let below = d.default_layer();
        let mut upper = d.layers[0].clone();
        upper.id = LayerId(9_999);
        upper.name = "Upper".into();
        d.layers.insert(0, upper);
        let above = LayerId(9_999);
        let mut frame = |layer| d.add_text_frame(sr, Rect::new(10.0, 10.0, 100.0, 100.0), layer, "x", ParaFormat::default()).unwrap().0;
        // Added first but on the upper layer, so drawn in front of the two added after it.
        let top = frame(above);
        let back = frame(below);
        let front = frame(below);
        let p = designcraft_geom::Point::new(50.0, 50.0);
        let stack = |d: &Document| d.hit_stack(sr, p, 2.0).collect::<Vec<_>>();
        assert_eq!(stack(&d), vec![top, front, back], "{sr:?}");
        if let SpreadRef::Doc(si) = sr {
            assert_eq!(d.hit_items(si, p, 2.0).collect::<Vec<_>>(), stack(&d));
            assert_eq!(d.hit_item(si, p, 2.0), Some(top));
        }

        d.item_mut(front).unwrap().hidden = true;
        assert_eq!(stack(&d), vec![top, back], "{sr:?}: hidden items are not picked");
        d.item_mut(front).unwrap().hidden = false;

        d.item_mut(back).unwrap().locked = true;
        let locked = if sr == SpreadRef::Doc(0) { vec![top, front, back] } else { vec![top, front] };
        assert_eq!(stack(&d), locked, "{sr:?}: locked items");
        d.item_mut(back).unwrap().locked = false;

        d.layer_mut(above).unwrap().visible = false;
        assert_eq!(stack(&d), vec![front, back], "{sr:?}: hidden layer");
        d.layer_mut(above).unwrap().visible = true;
        d.layer_mut(above).unwrap().locked = true;
        assert_eq!(stack(&d), vec![front, back], "{sr:?}: locked layer");
    }
}

/// Checking a document looks each frame up once: 20,000 text frames check in well under a
/// second (each lookup searched every item before).
#[test]
fn check_is_linear_in_the_frames() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    for i in 0..20_000 {
        let y = f64::from(i % 100);
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, y, 10.0, y + 1.0), lid, "x", ParaFormat::default()).unwrap();
    }
    let t = std::time::Instant::now();
    d.check().unwrap();
    assert!(t.elapsed() < std::time::Duration::from_secs(10), "{:?}", t.elapsed());
    // A frame its story names but the document doesn't have is still refused.
    let sid = *d.stories.keys().next().unwrap();
    Arc::make_mut(d.stories.get_mut(&sid).unwrap()).frames.push(ItemId(u64::MAX));
    assert!(matches!(d.check(), Err(DocError::NoItem(ItemId(u64::MAX)))));
}

#[test]
fn page_numbers_in_one_pass_match_page_number() {
    let mut d = crate::Document::new(&crate::build::NewDocument { pages: 12, facing_pages: false, ..Default::default() });
    let sec = |start, start_number| crate::Section {
        start,
        start_number,
        style: Default::default(),
        prefix: String::new(),
        marker: String::new(),
        include_prefix: false,
        layout: None,
    };
    // Out of order, a repeated start, continuing sections and one with its own number.
    d.sections = vec![sec(7, None), sec(2, Some(10)), sec(4, None), sec(7, Some(3)), sec(9, None), sec(11, Some(u32::MAX)), sec(12, None)];
    assert_eq!(d.page_numbers(14), (0..14).map(|i| d.page_number(i)).collect::<Vec<_>>());
    d.sections = vec![sec(3, None)];
    assert_eq!(d.page_numbers(6), (0..6).map(|i| d.page_number(i)).collect::<Vec<_>>());
    // Many continuing sections: one pass, not one walk per page.
    d.sections = (1..5000).map(|i| sec(i, None)).collect();
    assert_eq!(d.page_numbers(5000)[4999], 5000);
}

#[test]
fn adjust_text_ranges_tracks_and_prunes_hyperlinks_and_placeholders() {
    let mut d = doc();
    let sid = StoryId(1);
    d.hyperlinks.push(Hyperlink {
        id: 10,
        name: "Link".into(),
        source: HyperlinkSource::Text { story: sid, start: 10, end: 20 },
        dest: HyperlinkDest::Url("https://example.com".into()),
        visible: false,
    });
    d.data_merge.placeholders.push(crate::Placeholder {
        id: 20,
        source_id: 1,
        field: "Name".into(),
        role: crate::PlaceholderRole::Text,
        anchor: crate::PlaceholderAnchor::Text { story: sid, start: 10, end: 20 },
    });

    // 1. Insert before range (at 5, length 3) -> both move by 3: 13..23
    d.adjust_text_ranges(sid, 5..5, 3);
    assert_eq!(d.hyperlinks[0].source, HyperlinkSource::Text { story: sid, start: 13, end: 23 });
    assert_eq!(d.data_merge.placeholders[0].anchor, crate::PlaceholderAnchor::Text { story: sid, start: 13, end: 23 });

    // 2. Pure insert at start (at 13, length 2) -> shifts forward: 15..25
    d.adjust_text_ranges(sid, 13..13, 2);
    assert_eq!(d.hyperlinks[0].source, HyperlinkSource::Text { story: sid, start: 15, end: 25 });

    // 3. Insert inside range (at 18, length 4) -> end expands: 15..29
    d.adjust_text_ranges(sid, 18..18, 4);
    assert_eq!(d.hyperlinks[0].source, HyperlinkSource::Text { story: sid, start: 15, end: 29 });

    // 4. Typing at the very end of the range (at 29, length 3) -> does not expand range
    d.adjust_text_ranges(sid, 29..29, 3);
    assert_eq!(d.hyperlinks[0].source, HyperlinkSource::Text { story: sid, start: 15, end: 29 });

    // 5. Insert after range (at 35, length 5) -> no change
    d.adjust_text_ranges(sid, 35..35, 5);
    assert_eq!(d.hyperlinks[0].source, HyperlinkSource::Text { story: sid, start: 15, end: 29 });

    // 6. Delete before range (0..5, length 0) -> shifts back by 5: 10..24
    d.adjust_text_ranges(sid, 0..5, 0);
    assert_eq!(d.hyperlinks[0].source, HyperlinkSource::Text { story: sid, start: 10, end: 24 });

    // 7. Delete inside range (12..16, length 0) -> end shrinks by 4: 10..20
    d.adjust_text_ranges(sid, 12..16, 0);
    assert_eq!(d.hyperlinks[0].source, HyperlinkSource::Text { story: sid, start: 10, end: 20 });

    // 8. Delete across start boundary (8..14, length 0) -> surviving start is 8, end is 14
    d.adjust_text_ranges(sid, 8..14, 0);
    assert_eq!(d.hyperlinks[0].source, HyperlinkSource::Text { story: sid, start: 8, end: 14 });

    // 9. Delete entire range (5..20, length 0) -> pruned
    d.adjust_text_ranges(sid, 5..20, 0);
    assert!(d.hyperlinks.is_empty());
    assert!(d.data_merge.placeholders.is_empty());
}

#[test]
fn adjust_text_ranges_preserves_zero_length_ranges_and_drops_inverted() {
    let mut d = doc();
    let sid = StoryId(1);
    // Zero-length placeholder (e.g. created at caret)
    d.data_merge.placeholders.push(crate::Placeholder {
        id: 1,
        source_id: 1,
        field: "CaretPh".into(),
        role: crate::PlaceholderRole::Hyperlink,
        anchor: crate::PlaceholderAnchor::Text { story: sid, start: 10, end: 10 },
    });
    // Inverted hyperlink from corrupt input
    d.hyperlinks.push(Hyperlink {
        id: 2,
        name: "Inverted".into(),
        source: HyperlinkSource::Text { story: sid, start: 25, end: 15 },
        dest: HyperlinkDest::Url("https://example.com".into()),
        visible: false,
    });

    // 1. Inverted range is pruned on edit
    d.adjust_text_ranges(sid, 0..0, 2);
    assert!(d.hyperlinks.is_empty(), "inverted range must be dropped");

    // 2. Zero-length placeholder shifts when text is inserted before it (at 0, len 5) -> 15..15
    assert_eq!(d.data_merge.placeholders[0].anchor, crate::PlaceholderAnchor::Text { story: sid, start: 12, end: 12 });
    d.adjust_text_ranges(sid, 0..0, 5);
    assert_eq!(d.data_merge.placeholders[0].anchor, crate::PlaceholderAnchor::Text { story: sid, start: 17, end: 17 });

    // 3. Zero-length placeholder shifts when text is deleted before it (0..7) -> 10..10
    d.adjust_text_ranges(sid, 0..7, 0);
    assert_eq!(d.data_merge.placeholders[0].anchor, crate::PlaceholderAnchor::Text { story: sid, start: 10, end: 10 });

    // 4. Deleting text enclosing the zero-length placeholder collapses it to the deletion start without pruning
    d.adjust_text_ranges(sid, 5..15, 0);
    assert_eq!(d.data_merge.placeholders[0].anchor, crate::PlaceholderAnchor::Text { story: sid, start: 5, end: 5 });
}

#[test]
fn move_text_ranges_tracks_hyperlinks_and_placeholders() {
    let mut d = doc();
    let sid = StoryId(1);
    d.hyperlinks.push(Hyperlink {
        id: 1,
        name: "Inside".into(),
        source: HyperlinkSource::Text { story: sid, start: 22, end: 28 },
        dest: HyperlinkDest::Url("https://example.com/inside".into()),
        visible: false,
    });
    d.hyperlinks.push(Hyperlink {
        id: 2,
        name: "Between".into(),
        source: HyperlinkSource::Text { story: sid, start: 5, end: 10 },
        dest: HyperlinkDest::Url("https://example.com/between".into()),
        visible: false,
    });

    // Move block 20..30 to position 0 (before both links).
    // The moved block (length 10) lands at 0..10.
    // The link inside (22..28, relative offset +2..+8) becomes 2..8.
    // The link originally at 5..10 shifts forward by 10 to 15..20.
    d.move_text_ranges(sid, 20..30, 0);

    let inside = d.hyperlinks.iter().find(|h| h.id == 1).unwrap();
    let between = d.hyperlinks.iter().find(|h| h.id == 2).unwrap();
    assert_eq!(inside.source, HyperlinkSource::Text { story: sid, start: 2, end: 8 });
    assert_eq!(between.source, HyperlinkSource::Text { story: sid, start: 15, end: 20 });
    assert_eq!(d.hyperlinks[0].id, 1, "original list order in doc.hyperlinks must be preserved");
    assert_eq!(d.hyperlinks[1].id, 2);
}

#[test]
fn set_story_text_prunes_story_hyperlinks_and_placeholders() {
    let mut d = doc();
    let lid = d.default_layer();
    let (_, sid1) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 100.0, 100.0), lid, "initial one", ParaFormat::default()).unwrap();
    let (_, sid2) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(110.0, 10.0, 200.0, 100.0), lid, "initial two", ParaFormat::default()).unwrap();

    d.hyperlinks.push(Hyperlink {
        id: 1,
        name: "Link1".into(),
        source: HyperlinkSource::Text { story: sid1, start: 0, end: 7 },
        dest: HyperlinkDest::Url("https://example.com/1".into()),
        visible: false,
    });
    d.hyperlinks.push(Hyperlink {
        id: 2,
        name: "Link2".into(),
        source: HyperlinkSource::Text { story: sid2, start: 0, end: 7 },
        dest: HyperlinkDest::Url("https://example.com/2".into()),
        visible: false,
    });
    d.data_merge.placeholders.push(crate::Placeholder {
        id: 10,
        source_id: 1,
        field: "Ph1".into(),
        role: crate::PlaceholderRole::Text,
        anchor: crate::PlaceholderAnchor::Text { story: sid1, start: 0, end: 7 },
    });
    d.data_merge.placeholders.push(crate::Placeholder {
        id: 20,
        source_id: 1,
        field: "Ph2".into(),
        role: crate::PlaceholderRole::Text,
        anchor: crate::PlaceholderAnchor::Text { story: sid2, start: 0, end: 7 },
    });

    d.set_story_text(sid1, "Replacement story text").unwrap();

    // sid1 hyperlinks and placeholders must be pruned
    assert!(d.hyperlinks.iter().all(|h| match &h.source {
        HyperlinkSource::Text { story, .. } => *story != sid1,
        _ => true,
    }));
    assert!(d.data_merge.placeholders.iter().all(|ph| match &ph.anchor {
        crate::PlaceholderAnchor::Text { story, .. } => *story != sid1,
        _ => true,
    }));

    // sid2 hyperlinks and placeholders must be preserved
    assert_eq!(d.hyperlinks.len(), 1);
    assert_eq!(d.hyperlinks[0].id, 2);
    assert_eq!(d.data_merge.placeholders.len(), 1);
    assert_eq!(d.data_merge.placeholders[0].id, 20);
}

/// Many note references put in at once each get a note with an id of its own, in one pass.
#[test]
fn many_note_references_get_their_notes_at_once() {
    let n = 20_000;
    let mut st = Story::new(StoryId(1));
    let refs = format!("{}{}", FOOTNOTE_REF.to_string().repeat(n), crate::ENDNOTE_REF.to_string().repeat(n));
    st.insert(0, &refs);
    assert_eq!((st.notes.len(), st.endnotes.len()), (n, n));
    let ids: std::collections::HashSet<u64> = st.notes.iter().map(|x| x.id).collect();
    assert_eq!(ids.len(), n);
    let ids: std::collections::HashSet<u64> = st.endnotes.iter().map(|x| x.id).collect();
    assert_eq!(ids.len(), n);
}

/// An existing note whose id is `u64::MAX` can't be counted past: the next note still gets an id
/// of its own.
#[test]
fn note_ids_survive_a_maximal_existing_id() {
    let mut st = Story::new(StoryId(1));
    st.insert(0, &FOOTNOTE_REF.to_string());
    st.insert(0, &crate::ENDNOTE_REF.to_string());
    Arc::make_mut(&mut st.notes[0]).id = u64::MAX;
    Arc::make_mut(&mut st.endnotes[0]).id = u64::MAX;
    st.insert(0, &FOOTNOTE_REF.to_string());
    st.insert(0, &crate::ENDNOTE_REF.to_string());
    assert_ne!(st.notes[0].id, st.notes[1].id);
    assert_ne!(st.endnotes[0].id, st.endnotes[1].id);
}

/// Exceptions are read in one pass: breaks are char positions of the lowercased word, ranked by
/// how many tildes mark them; `\~` is part of the word; a tilde before the first letter means
/// never hyphenate and tildes after the last are ignored; a long exception full of breaks takes no
/// longer than its length.
#[test]
fn hyphenation_exceptions_are_read_in_one_pass() {
    let mut d = Document::new(&NewDocument::default());
    d.hyphenation_exceptions = vec!["Ty~~po~graph~y~".into(), "İs~tanbul".into(), "~ne~ver".into(), "a\\~b~c".into()];
    let map = d.hyphenation_exception_map();
    let t = &map["typography"];
    assert_eq!(t.iter().map(|b| b.0).collect::<Vec<_>>(), [2, 4, 9]);
    assert!(t[0].1 > t[1].1, "`~~` ranks below `~`: {t:?}");
    // `İ` lowercases to two chars: positions count the lowercased word.
    assert_eq!(map["i\u{307}stanbul"].iter().map(|b| b.0).collect::<Vec<_>>(), [3]);
    assert!(map["never"].is_empty(), "a leading tilde: never hyphenate");
    assert_eq!(map["a~bc"].iter().map(|b| b.0).collect::<Vec<_>>(), [3], "`\\~` is a letter, not a break");
    // No tilde: never hyphenate in the document's list, a plain word in a user dictionary.
    assert_eq!(parse_hyphenation_exception("plain", true).1, Some(vec![]));
    assert_eq!(parse_hyphenation_exception("plain", false).1, None);
    d.hyphenation_exceptions = vec!["a~".repeat(200_000)];
    let t = std::time::Instant::now();
    let map = d.hyphenation_exception_map();
    assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
    assert_eq!(map.values().next().map(Vec::len), Some(199_999));
}

/// A layer's objects wrap text when it is visible, and when it is hidden unless it suppresses
/// wrap when hidden.
#[test]
fn layer_wraps_text_unless_hidden_and_suppressed() {
    let d = doc();
    let mut l = d.layers[0].clone();
    for (visible, suppress, wraps) in [(true, false, true), (true, true, true), (false, false, true), (false, true, false)] {
        (l.visible, l.suppress_wrap_when_hidden) = (visible, suppress);
        assert_eq!(l.wraps_text(), wraps, "visible {visible}, suppress {suppress}");
    }
}

#[test]
fn move_pages_reorders_contiguous_and_disjoint_pages_with_items_and_sections() {
    let mut d = Document::new(&NewDocument { pages: 6, facing_pages: true, ..Default::default() });
    let lid = d.default_layer();
    let mut item_by_page = Vec::new();
    for abs in 0..6 {
        let (si, pi) = d.page_loc(abs).unwrap();
        let x0 = d.spreads[si].pages[pi].x;
        let (id, _) = d
            .add_text_frame(SpreadRef::Doc(si), Rect::new(x0 + 10.0, 10.0, x0 + 60.0, 60.0), lid, &format!("p{abs}"), ParaFormat::default())
            .unwrap();
        item_by_page.push(id);
    }
    let page_ids: Vec<PageId> = (0..6).map(|i| d.page(i).unwrap().id).collect();
    d.sections.push(Section {
        start: 3,
        start_number: Some(10),
        style: Default::default(),
        prefix: String::new(),
        marker: String::new(),
        include_prefix: false,
        layout: None,
    });

    // Move non-contiguous pages [1, 4] (repeated index deduplicated) to end (`insert_at = 6`).
    d.move_pages(&[4, 1, 1], 6).unwrap();
    d.check().unwrap();
    let order = |d: &Document| (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>();
    assert_eq!(order(&d), [page_ids[0], page_ids[2], page_ids[3], page_ids[5], page_ids[1], page_ids[4]]);
    for (orig, id) in item_by_page.iter().enumerate() {
        let expected_abs = order(&d).iter().position(|pid| *pid == page_ids[orig]).unwrap();
        assert_eq!(d.page_of_item(*id), Some(expected_abs), "item follows page {orig}");
    }
    // Page 3 moved from index 3 to index 2; the section starting at it followed.
    assert_eq!(d.sections.iter().find(|s| s.start_number == Some(10)).map(|s| s.start), Some(2));

    // Move contiguous slice [4, 5] before index 1 (backward).
    d.move_pages(&[4, 5], 1).unwrap();
    d.check().unwrap();
    assert_eq!(order(&d), [page_ids[0], page_ids[1], page_ids[4], page_ids[2], page_ids[3], page_ids[5]]);

    // Moving the section's start page moves the section start to the next staying page.
    let s_start = d.sections.iter().find(|s| s.start_number == Some(10)).unwrap().start;
    assert_eq!(s_start, 4);
    d.move_pages(&[4], 0).unwrap();
    d.check().unwrap();
    assert_eq!(d.sections.iter().find(|s| s.start_number == Some(10)).map(|s| s.start), Some(5));
}

#[test]
fn move_pages_validates_bounds_and_moves_pages_out_of_fixed_spreads() {
    let mut d = Document::new(&NewDocument { pages: 4, facing_pages: true, ..Default::default() });
    let before = d.spreads.clone();
    assert!(matches!(d.move_pages(&[0, 9], 1), Err(DocError::NoPage(9))));
    assert!(matches!(d.move_pages(&[0], 5), Err(DocError::NoPage(5))));
    assert_eq!(d.spreads, before);

    d.page_to_spread(3, 1).unwrap();
    let fixed = d.spreads.clone();
    assert!(d.move_pages(&[0, 1], 0).is_ok());
    assert!(d.move_pages(&[0, 1], 2).is_ok());
    assert_eq!(d.spreads, fixed);
    assert!(matches!(d.move_pages(&[0], 2), Err(DocError::Invalid(_))));
    assert_eq!(d.spreads, fixed);
    let ids = |d: &Document| (0..4).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>();
    let was = ids(&d);
    d.move_pages(&[0, 1], 4).unwrap();
    assert_eq!(ids(&d), [was[2], was[3], was[0], was[1]]);
    assert_eq!(d.spreads.iter().find(|sp| sp.id == fixed[1].id).map(|sp| (sp.pages.len(), sp.allow_shuffle)), Some((2, false)));
}

#[test]
fn move_pages_preserves_entire_moved_numbered_sections() {
    let sec = |start: usize, start_number: Option<u32>, style: NumberStyle, prefix: &str| Section {
        start,
        start_number,
        style,
        prefix: prefix.into(),
        marker: String::new(),
        include_prefix: false,
        layout: None,
    };

    // 1. Move all pages of the last section ([4, 5]) earlier to index 2.
    let mut d = Document::new(&NewDocument { pages: 6, facing_pages: false, ..Default::default() });
    d.sections.push(sec(4, Some(10), NumberStyle::UpperRoman, "R-"));
    d.move_pages(&[4, 5], 2).unwrap();
    d.check().unwrap();
    assert_eq!(d.sections.len(), 2);
    assert_eq!(d.sections[1].start, 2);
    assert_eq!(d.sections[1].style, NumberStyle::UpperRoman);
    assert_eq!(d.sections[1].prefix, "R-");
    assert_eq!((d.page_number(2), d.page_number(3)), (10, 11));

    // 2. Move all pages of the last section ([4, 5]) to the front (index 0).
    let mut d = Document::new(&NewDocument { pages: 6, facing_pages: false, ..Default::default() });
    d.sections.push(sec(4, Some(10), NumberStyle::UpperRoman, "R-"));
    d.move_pages(&[4, 5], 0).unwrap();
    d.check().unwrap();
    assert_eq!(d.sections.len(), 2);
    assert_eq!((d.sections[0].start, d.sections[0].style, d.page_number(0)), (0, NumberStyle::UpperRoman, 10));
    assert_eq!((d.sections[1].start, d.sections[1].style, d.page_number(2)), (2, NumberStyle::Arabic, 1));

    // 3. Move an entire middle section ([2, 3]) past a third section ([4, 5]) to the end (index 6).
    let mut d = Document::new(&NewDocument { pages: 6, facing_pages: false, ..Default::default() });
    d.sections.push(sec(2, Some(1), NumberStyle::UpperLetters, "A-"));
    d.sections.push(sec(4, Some(5), NumberStyle::LowerRoman, "r-"));
    d.move_pages(&[2, 3], 6).unwrap();
    d.check().unwrap();
    assert_eq!(d.sections.len(), 3);
    assert_eq!((d.sections[0].start, d.sections[0].style), (0, NumberStyle::Arabic));
    assert_eq!((d.sections[1].start, d.sections[1].style, d.sections[1].prefix.as_str(), d.page_number(2)), (2, NumberStyle::LowerRoman, "r-", 5));
    assert_eq!((d.sections[2].start, d.sections[2].style, d.sections[2].prefix.as_str(), d.page_number(4)), (4, NumberStyle::UpperLetters, "A-", 1));

    // 4. Move an entire single-page middle section ([2]) to the end, and move the first section ([0, 1]) to the end.
    let mut d = Document::new(&NewDocument { pages: 5, facing_pages: false, ..Default::default() });
    d.sections.push(sec(2, Some(20), NumberStyle::UpperLetters, "M-"));
    d.sections.push(sec(3, Some(30), NumberStyle::LowerRoman, "L-"));
    d.move_pages(&[2], 5).unwrap();
    d.check().unwrap();
    assert_eq!(d.sections.len(), 3);
    assert_eq!((d.sections[2].start, d.sections[2].style, d.page_number(4)), (4, NumberStyle::UpperLetters, 20));

    let mut d = Document::new(&NewDocument { pages: 6, facing_pages: false, ..Default::default() });
    d.sections.push(sec(2, Some(1), NumberStyle::UpperLetters, "A-"));
    d.sections.push(sec(4, Some(5), NumberStyle::LowerRoman, "r-"));
    d.move_pages(&[0, 1], 6).unwrap();
    d.check().unwrap();
    assert_eq!(d.sections.len(), 3);
    assert_eq!(d.sections[0].start, 0);
}

/// Every page's guides as offsets from the page: (vertical, spread, offset), by page.
fn guide_offsets(d: &Document) -> std::collections::BTreeMap<PageId, Vec<(bool, bool, f64)>> {
    d.spreads
        .iter()
        .flat_map(|s| &s.pages)
        .map(|p| {
            let of = |g: &Guide| {
                let vertical = g.orientation == Orientation::Vertical;
                (vertical, g.spread, if vertical { g.position - p.x } else { g.position })
            };
            (p.id, p.guides.iter().map(of).collect())
        })
        .collect()
}

#[test]
fn inserting_before_a_page_keeps_its_pasteboard_spread_guide() {
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: true, ..Default::default() });
    let page = &mut Arc::make_mut(&mut d.spreads[0]).pages[0];
    let owner = page.id;
    let offset = -30.0;
    page.guides.push(Guide {
        orientation: Orientation::Vertical,
        position: page.x + offset,
        spread: true,
        locked: false,
        layer: None,
        liquid: false,
    });

    // The temporary layout puts the guide over the new first page. The two pages
    // then end up in different spreads.
    d.insert_pages(None, 1, None).unwrap();
    let guides: Vec<_> = d.spreads.iter().flat_map(|sp| &sp.pages).flat_map(|p| p.guides.iter().map(|g| (p.id, g.position - p.x))).collect();
    assert_eq!(guides, [(owner, offset)]);
}

#[test]
fn ruler_guides_keep_their_place_on_their_page_when_pages_change() {
    // A page guide, a spread guide, one on the pasteboard and a horizontal one on every page.
    let make = |pages: usize, facing: bool, rtl: bool| {
        let mut d = Document::new(&NewDocument { pages, facing_pages: facing, ..Default::default() });
        d.settings.right_to_left_binding = rtl;
        d.repaginate();
        for sp in &mut d.spreads {
            for p in &mut Arc::make_mut(sp).pages {
                for (orientation, offset, spread) in [
                    (Orientation::Vertical, 50.0, false),
                    (Orientation::Vertical, 80.0, true),
                    (Orientation::Vertical, -30.0, false),
                    (Orientation::Horizontal, 70.0, false),
                ] {
                    let position = if orientation == Orientation::Vertical { p.x + offset } else { offset };
                    p.guides.push(Guide { orientation, position, spread, locked: false, layer: None, liquid: false });
                }
            }
        }
        d
    };
    let check = |d: &Document, before: &std::collections::BTreeMap<PageId, Vec<(bool, bool, f64)>>, what: String| {
        for (id, guides) in guide_offsets(d) {
            // Inserted pages have none.
            if let Some(was) = before.get(&id) {
                assert_eq!(&guides, was, "{what}, page {id:?}");
            }
        }
    };
    for (facing, rtl) in [(true, false), (true, true), (false, false)] {
        for n in [3, 6] {
            let d = make(n, facing, rtl);
            let before = guide_offsets(&d);
            let case = |op: &str| format!("{n} pages, facing {facing}, rtl {rtl}, {op}");
            for count in 1..=4 {
                for after in [None, Some(0), Some(1), Some(n / 2), Some(n - 1)] {
                    let mut d = d.clone();
                    d.insert_pages(after, count, None).unwrap();
                    check(&d, &before, case(&format!("insert {count} after {after:?}")));
                }
            }
            for gone in [vec![0], vec![1], vec![n / 2], vec![n - 1], vec![0, 1], vec![0, n - 1]] {
                let mut d = d.clone();
                d.delete_pages(&gone).unwrap();
                check(&d, &before, case(&format!("delete {gone:?}")));
            }
            for from in 0..n {
                for to in 0..n {
                    let mut d = d.clone();
                    d.move_page(from, to).unwrap();
                    check(&d, &before, case(&format!("move {from} to {to}")));
                }
            }
            for (pages, at) in [(vec![0, 2], n), (vec![n - 1], 0), (vec![1, 2], 0)] {
                let mut d = d.clone();
                d.move_pages(&pages, at).unwrap();
                check(&d, &before, case(&format!("move {pages:?} before {at}")));
            }
            for abs in 0..n {
                for to in 0..d.spreads.len() {
                    let mut d = d.clone();
                    d.page_to_spread(abs, to).unwrap();
                    check(&d, &before, case(&format!("page {abs} to spread {to}")));
                }
            }
            // A section start (and book pagination) renumbers, which moves pages across the spine.
            for (start, number) in [(0, 2), (1, 1), (2, 2)] {
                let mut d = d.clone();
                d.sections = vec![Section {
                    start,
                    start_number: Some(number),
                    style: Default::default(),
                    prefix: String::new(),
                    marker: String::new(),
                    include_prefix: false,
                    layout: None,
                }];
                d.repaginate();
                check(&d, &before, case(&format!("page {start} numbered {number}")));
            }
        }
    }
}

#[test]
fn repaginating_only_when_pages_are_on_the_wrong_side_keeps_the_spreads_otherwise() {
    let mut d = Document::new(&NewDocument { pages: 5, facing_pages: true, ..Default::default() });
    d.repaginate();
    let (ids, next) = (d.spreads.iter().map(|s| s.id).collect::<Vec<_>>(), d.alloc());
    assert!(!d.repaginate_if_needed(), "pages 1 to 5 are where they belong");
    assert_eq!(d.spreads.iter().map(|s| s.id).collect::<Vec<_>>(), ids, "spread ids");
    assert_eq!(d.alloc(), next + 1, "no id was used up");
    // Numbered from 2, the same pages are on the wrong side: the number is right, the layout isn't.
    d.sections[0].start_number = Some(2);
    let sides = |d: &Document| d.spreads.iter().flat_map(|s| s.pages.iter().map(|p| p.side)).collect::<Vec<_>>();
    let wrong = sides(&d);
    assert!(d.repaginate_if_needed());
    assert_ne!(sides(&d), wrong);
    let (ids, sides_now) = (d.spreads.iter().map(|s| s.id).collect::<Vec<_>>(), sides(&d));
    assert!(!d.repaginate_if_needed());
    assert_eq!((d.spreads.iter().map(|s| s.id).collect::<Vec<_>>(), sides(&d)), (ids, sides_now));
}

/// Table to text keeps what the cells' marks carry: a footnote's text, an index reference's topic,
/// an anchor and the cross-reference that names it.
#[test]
fn a_table_turned_to_text_keeps_what_its_cells_marks_carry() {
    let mut st = Story::new(StoryId(1));
    let mut t = crate::table::Table::new(1, 1, 2, 0, 0, 80.0);
    let left = &mut t.cell_mut(0, 0).unwrap().text;
    left.insert(0, "Left");
    left.insert_note(4, "Cell note", ParaFormat::default());
    left.insert_index_ref(0, crate::index::IndexRef { topics: vec!["Cell topic".into()], ..Default::default() });
    let right = &mut t.cell_mut(0, 1).unwrap().text;
    right.insert(0, "Right");
    let anchor = right.insert_anchor(0, "Cell anchor");
    right.insert_xref(right.len(), crate::xref::CrossRef { target: anchor, ..Default::default() });
    st.insert_table(0, t);
    st.tables_to_text();
    assert!(st.tables.is_empty(), "{:?}", st.text);
    assert!(st.notes.iter().any(|n| n.text.text.contains("Cell note")), "{:?}", st.notes);
    assert!(st.index_refs.iter().any(|r| r.topics == ["Cell topic"]), "{:?}", st.index_refs);
    assert!(st.anchors.iter().any(|a| a.id == anchor && a.name == "Cell anchor"), "{:?}", st.anchors);
    assert!(st.xrefs.iter().any(|x| x.target == anchor), "{:?}", st.xrefs);
}

/// Cells cut from text take what its marks hold, except for a kind that a separator took a mark of:
/// its first payload would land on the second mark.
#[test]
fn cells_cut_from_text_take_what_its_marks_hold() {
    let mut st = Story::with_text(StoryId(1), "Left|Right", ParaFormat::default());
    st.insert_index_ref(10, crate::index::IndexRef { topics: vec!["Right topic".into()], ..Default::default() });
    st.insert_endnote(5, "Right endnote", ParaFormat::default()).unwrap();
    st.insert_note(5, "Right note", ParaFormat::default()).unwrap();
    st.insert_note(4, "Left note", ParaFormat::default()).unwrap();
    st.insert_index_ref(0, crate::index::IndexRef { topics: vec!["Left topic".into()], ..Default::default() });
    let cut = |separator: &str| {
        let data: Vec<String> = st.text.split(separator).map(String::from).collect();
        let mut t = crate::table::Table::from_strings(1, &[data], 80.0, &ParaFormat::default(), &CharFormat::default());
        t.adopt_marks(&st.extract(0..st.len()));
        [0, 1].map(|c| t.cell(0, c).unwrap().text.clone())
    };
    let notes = |cell: &Story| cell.notes.iter().map(|n| n.text.text.clone()).collect::<Vec<_>>();
    let topics = |cell: &Story| cell.index_refs.iter().flat_map(|r| r.topics.clone()).collect::<Vec<_>>();

    let [left, right] = cut("|");
    assert_eq!((notes(&left), notes(&right)), (vec!["Left note".into()], vec!["Right note".into()]));
    assert_eq!((topics(&left), topics(&right)), (vec!["Left topic".into()], vec!["Right topic".into()]));
    assert_eq!(right.endnotes[0].text.text, "Right endnote");

    let [left, right] = cut(&format!("{}|", crate::notes::FOOTNOTE_REF));
    assert_eq!((notes(&left), notes(&right)), (vec![], vec![String::new()]), "no note lands on another's mark");
    assert_eq!((topics(&left), topics(&right)), (vec!["Left topic".into()], vec!["Right topic".into()]));
}

/// An anchor moved into a table's cell or a note keeps its id, so the story's next anchor takes
/// another one, however deep the cell is among those lookups reach.
#[test]
fn a_new_anchor_takes_no_id_held_inside_the_storys_tables_and_notes() {
    use crate::table::{TABLE_LOOKUP_DEPTH, Table};
    const SID: StoryId = StoryId(7);
    // Text of the story with `n` anchors, the last of which has the highest id.
    let text = |n: usize| {
        let mut st = Story::with_text(SID, "Topic", ParaFormat::default());
        let last = (0..n).map(|k| st.insert_anchor(st.len(), &format!("Anchor {k}"))).last().unwrap();
        (st, last)
    };
    // `src` cut into the one cell of a table, as Convert Text to Table does, above table `inner`.
    let table = |id: usize, src: &Story, inner: Option<Table>| {
        let mut t = Table::from_strings(id as u64, &[vec![src.text.clone()]], 80.0, &ParaFormat::default(), &CharFormat::default());
        t.adopt_marks(&src.extract(0..src.len()));
        if let Some(inner) = inner {
            let cell = &mut t.cells[0].text;
            cell.insert_table(cell.len(), inner);
        }
        t
    };
    // `t`, which has id `depth`, in the cell of a table in the cell of a table, `depth` deep.
    let nested = |t: Table, depth: usize| (1..depth).rev().fold(t, |t, id| table(id, &Story::new(SID), Some(t)));
    let next_after = |t: Table| {
        let mut st = Story::new(SID);
        st.insert_table(0, t);
        let made = st.insert_anchor(st.len(), "New");
        st.check().unwrap();
        made
    };

    let (src, held) = text(1);
    for depth in [1, 2, TABLE_LOOKUP_DEPTH] {
        assert_ne!(next_after(nested(table(depth, &src, None), depth)), held, "{depth} deep");
    }
    // One level deeper is past every lookup; the anchor at the last level still counts.
    let past = table(TABLE_LOOKUP_DEPTH + 1, &text(3).0, None);
    assert!(next_after(nested(table(TABLE_LOOKUP_DEPTH, &src, Some(past)), TABLE_LOOKUP_DEPTH)) > held);

    for endnote in [false, true] {
        let mut st = Story::with_text(SID, "Body", ParaFormat::default());
        if endnote {
            st.insert_endnote(0, "", ParaFormat::default()).unwrap();
        } else {
            st.insert_note(0, "", ParaFormat::default()).unwrap();
        }
        let notes = if endnote { &mut st.endnotes } else { &mut st.notes };
        std::sync::Arc::make_mut(&mut notes[0]).text = src.clone();
        assert_ne!(st.insert_anchor(st.len(), "New"), held, "endnote: {endnote}");
    }
}

/// A device or namespace prefix reaches another host (`\??\UNC\h\s`) or a system device; a drive letter
/// without a root names a folder the path doesn't. Local paths of every other form stay accepted.
#[test]
fn file_paths_that_name_a_host_or_device_are_refused() {
    for path in [r"\??\UNC\h\s", r"\\?\UNC\h\s", "/??/UNC/h", r"\.\pipe\x", "//./pipe/x", r"\?\C:\x", "C:x.pdf"] {
        assert!(!is_safe_file_path(path), "{path} is accepted");
    }
    for path in ["docs/a.pdf", r"docs\a.pdf", "../a.pdf", "./a.pdf", r"C:\a.pdf", "C:/a.pdf", "/home/a.pdf", r"\home\a.pdf", "/../a.pdf"] {
        assert!(is_safe_file_path(path), "{path} is refused");
    }
}

#[test]
fn a_member_of_a_moved_group_is_on_the_groups_page() {
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: true, ..Default::default() });
    let lid = d.default_layer();
    let (left, right) = (d.spreads[1].pages[0].x, d.spreads[1].pages[1].x);
    let r = Rect::new(left + 36.0, 36.0, left + 136.0, 136.0);
    let (a, _) = d.add_text_frame(SpreadRef::Doc(1), r, lid, "", ParaFormat::default()).unwrap();
    let member = d.take_item(a).unwrap();
    let mut group = crate::item::Item::new(ItemId(d.alloc()), lid, crate::item::Shape::Group, Default::default());
    group.content = crate::item::Content::Group { items: vec![member] };
    let gid = d.insert_item(SpreadRef::Doc(1), group, None).unwrap();
    assert_eq!(d.page_of_item(a), Some(1));

    // Moving a group changes only the group's transform.
    d.item_mut(gid).unwrap().xf = designcraft_geom::Affine::translate((right - left, 0.0));
    assert_eq!(d.page_of_item(a), Some(2));
    assert_eq!(d.pages_of_items(&[a].into_iter().collect()).get(&a), Some(&2));
}

#[test]
fn tagged_objects_in_moved_groups_are_ordered_by_their_place_on_the_page() {
    use designcraft_geom::Affine;
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: true, ..Default::default() });
    let lid = d.default_layer();
    let (left, right) = (d.spreads[1].pages[0].x, d.spreads[1].pages[1].x);
    let mut frame = |y: f64| {
        let r = Rect::new(left + 36.0, y, left + 136.0, y + 50.0);
        let (id, _) = d.add_text_frame(SpreadRef::Doc(1), r, lid, "", ParaFormat::default()).unwrap();
        d.item_mut(id).unwrap().xml_tag = "Story".into();
        id
    };
    let (alone, member) = (frame(200.0), frame(300.0));
    // The member sits in a group in a group; both groups are moved up.
    let up = Affine::translate((0.0, -60.0));
    let mut item = d.take_item(member).unwrap();
    for _ in 0..2 {
        let mut group = crate::item::Item::new(ItemId(d.alloc()), lid, crate::item::Shape::Group, Default::default());
        group.content = crate::item::Content::Group { items: vec![item] };
        group.xf = up;
        item = std::sync::Arc::new(group);
    }
    let outer = d.insert_item(SpreadRef::Doc(1), std::sync::Arc::unwrap_or_clone(item), None).unwrap();
    assert_eq!(d.tagged_items(), [member, alone], "300 - 60 - 60 is above 200");

    d.item_mut(outer).unwrap().xf = Affine::translate((right - left, -60.0));
    assert_eq!(d.tagged_items(), [alone, member], "the member is on the next page");
}
