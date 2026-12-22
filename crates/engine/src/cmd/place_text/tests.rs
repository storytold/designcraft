use super::*;

#[test]
fn autoflow_adds_no_pages_when_the_default_style_leaves_no_text_height() {
    use designcraft_doc::{TextFrameOptions, build::NewDocument};

    for primary in [false, true] {
        for vertical in [false, true] {
            let inset = if vertical { [0.0, 1000.0, 0.0, 1000.0] } else { [1000.0, 0.0, 1000.0, 0.0] };
            let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
            let name = d.styles.default_text_frame.clone();
            let os = d.styles_mut().object.iter_mut().find(|os| os.name == name).unwrap();
            os.text_frame = Some(TextFrameOptions { inset, ..Default::default() });
            let rect = d.page(0).unwrap().margin_rect();
            let layer = d.default_layer();
            let (id, sid) = d.add_text_frame(SpreadRef::Doc(0), rect, layer, "Body", ParaFormat::default()).unwrap();
            d.story_mut(sid).unwrap().vertical = vertical;
            assert_eq!(d.item(id).unwrap().bounds(), rect);
            assert!(d.item(id).unwrap().text_area().is_zero_area());

            autoflow(&mut d, sid, 3, "file.place", primary).unwrap();
            assert_eq!(d.page_count(), 1, "pages that hold none of the text go again");
            assert_eq!(d.story(sid).unwrap().text, "Body");
            assert!(designcraft_compose::compose_story(&d, sid, &Default::default()).overset_at.is_some());
            d.check().unwrap();
        }
    }
}

#[test]
fn autoflow_adds_no_pages_when_the_default_style_leaves_no_column_width() {
    use designcraft_doc::{TextFrameOptions, build::NewDocument};

    // Two columns whose gutter is wider than the frame: the text area has a size, the columns none.
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
    let name = d.styles.default_text_frame.clone();
    let os = d.styles_mut().object.iter_mut().find(|os| os.name == name).unwrap();
    os.text_frame = Some(TextFrameOptions { columns: 2, gutter: 10000.0, ..Default::default() });
    let rect = d.page(0).unwrap().margin_rect();
    let layer = d.default_layer();
    let text = "lorem ipsum dolor sit amet ".repeat(400);
    let (id, sid) = d.add_text_frame(SpreadRef::Doc(0), rect, layer, text.trim(), ParaFormat::default()).unwrap();
    // The first frame has one column, so the story runs over into the frames autoflow adds.
    d.item_mut(id).and_then(|it| it.text_frame_mut()).unwrap().options = TextFrameOptions::default();

    let original = d.clone();
    autoflow(&mut d, sid, 3, "file.place", false).unwrap();
    assert_eq!(d.page_count(), 1, "pages that hold none of the text go again");
    assert_eq!(d.story(sid).unwrap().text, text.trim());
    d.check().unwrap();

    // A paragraph that spans both columns is set across the gutter, so autoflow goes on.
    let mut d = original;
    d.story_mut(sid).unwrap().paras[0].para.span_columns = Some(designcraft_doc::SpanColumns::Span(0));
    assert!(autoflow(&mut d, sid, 50, "file.place", false).unwrap() > 0);
    assert_eq!(designcraft_compose::compose_story(&d, sid, &Default::default()).overset_at, None);
}

#[test]
fn smart_reflow_keeps_the_document_when_the_default_style_leaves_no_text_height() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    s.edit(|d, _| {
        let name = d.styles.default_text_frame.clone();
        let os = d.styles_mut().object.iter_mut().find(|os| os.name == name).unwrap();
        os.text_frame = Some(designcraft_doc::TextFrameOptions { inset: [1000.0, 0.0, 1000.0, 0.0], ..Default::default() });
        let rect = d.page(0).unwrap().margin_rect();
        let layer = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), rect, layer, "Body", ParaFormat::default())?;
        d.settings.primary_story = Some(sid);
        Ok(())
    })
    .unwrap();
    s.execute("file.place", &json!({"name": "body.txt", "base64": super::super::file::base64_encode(b"Body"), "autoflow": true})).unwrap();
    assert_eq!(s.doc().unwrap().doc.page_count(), 1);
    let before = s.doc().unwrap().doc.clone();
    s.smart_reflow(None);
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc));
    s.smart_reflow(None);
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc));
}

#[test]
fn place_text_file_with_autoflow() {
    let dir = std::env::temp_dir().join(format!("dc-place-text-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.txt");
    let para = "The quick brown fox jumps over the lazy dog, again and again, to fill the page. ".repeat(12);
    std::fs::write(&path, vec![para.as_str(); 60].join("\n")).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "autoflow": true})).unwrap();
    assert!(r["pagesAdded"].as_u64().unwrap() >= 2, "{r}");
    assert_eq!(r["overset"], false);
    let d = &s.doc().unwrap().doc;
    let sid = StoryId(r["story"].as_u64().unwrap());
    assert_eq!(d.story(sid).unwrap().frames.len(), d.page_count());
    assert_eq!(d.story(sid).unwrap().paras.len(), 60);
    // Into the insertion point of another frame.
    let fr = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Start  end"})).unwrap();
    let sid2 = fr["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid2, "anchor": 6, "focus": 6})).unwrap();
    let small = dir.join("small.rtf");
    std::fs::write(&small, br"{\rtf1 {\b middle}}").unwrap();
    s.execute("file.place", &json!({"path": small.to_string_lossy()})).unwrap();
    let st = s.doc().unwrap().doc.story(StoryId(sid2)).unwrap().clone();
    assert_eq!(st.text, "Start middle end");
    assert_eq!(st.format_after(6).over.font_style.as_deref(), Some("Bold"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn autoflow_sets_one_frame_per_column() {
    // Regression (#625): autoflow set one frame across the margins, over the gutter.
    let dir = std::env::temp_dir().join(format!("dc-place-columns-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.txt");
    let para = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(12);
    std::fs::write(&path, vec![para.as_str(); 40].join("\n")).unwrap();
    for binding in ["leftToRight", "rightToLeft"] {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "Letter", "pages": 1, "columns": 2, "gutter": 18, "margins": 54})).unwrap();
        s.execute("layout.documentSetup", &json!({"binding": binding})).unwrap();
        let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "page": 1, "autoflow": true})).unwrap();
        assert_eq!(r["overset"], false, "{r}");
        let d = &s.doc().unwrap().doc;
        let frames = &d.story(StoryId(r["story"].as_u64().unwrap())).unwrap().frames;
        assert!(d.page_count() >= 3, "{binding}: {r}");
        // Two frames on every page but maybe the last, in column order, each on its column.
        assert!(frames.len() > 2 * (d.page_count() - 1), "{binding}: {} frames", frames.len());
        for (i, f) in frames.iter().enumerate() {
            let page = d.page_of_item(*f).unwrap();
            assert_eq!(page, i / 2, "{binding}: frame {i}");
            let mut cols = d.page(page).unwrap().column_rects();
            if binding == "rightToLeft" {
                cols.reverse();
            }
            assert_eq!(d.item(*f).unwrap().bounds(), cols[i % 2], "{binding}: frame {i}");
        }
    }
    // One column: one frame on the live area per page, as before.
    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 1, "margins": 54})).unwrap();
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "page": 1, "autoflow": true})).unwrap();
    let d = &s.doc().unwrap().doc;
    let frames = &d.story(StoryId(r["story"].as_u64().unwrap())).unwrap().frames;
    assert_eq!(frames.len(), d.page_count());
    for f in frames {
        assert_eq!(d.item(*f).unwrap().bounds(), d.page(d.page_of_item(*f).unwrap()).unwrap().margin_rect());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Autoflow follows dragged column guides: one frame per dragged column, on the first page and
/// on every page it adds.
#[test]
fn autoflow_sets_frames_on_dragged_columns() {
    let dir = std::env::temp_dir().join(format!("dc-place-dragged-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.txt");
    std::fs::write(&path, vec!["Lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(12); 40].join("\n")).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 1, "columns": 2, "gutter": 18, "margins": 54})).unwrap();
    // The margin box is 504 pt wide; the gutter is dragged left. There is no command for
    // dragging a column guide yet, so set what an import would leave, on the parent.
    let dragged = designcraft_doc::Columns { count: 2, gutter: 18.0, positions: Some(vec![0.0, 150.0, 170.0, 504.0]) };
    s.edit(|d, _| {
        for pg in &mut std::sync::Arc::make_mut(&mut d.parents[0]).pages {
            pg.columns = dragged.clone();
        }
        d.sync_parent_margins();
        Ok(())
    })
    .unwrap();
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "page": 1, "autoflow": true})).unwrap();
    assert_eq!(r["overset"], false, "{r}");
    let d = &s.doc().unwrap().doc;
    assert!(d.page_count() >= 3, "{r}");
    let frames = &d.story(StoryId(r["story"].as_u64().unwrap())).unwrap().frames;
    assert!(frames.len() > 2 * (d.page_count() - 1), "{} frames", frames.len());
    for (i, f) in frames.iter().enumerate() {
        let page = d.page_of_item(*f).unwrap();
        assert_eq!(page, i / 2, "frame {i}");
        let m = d.page(page).unwrap().margin_rect();
        let (x0, x1) = [(0.0, 150.0), (170.0, 504.0)][i % 2];
        assert_eq!(d.item(*f).unwrap().bounds(), Rect::new(m.x0 + x0, m.y0, m.x0 + x1, m.y1), "frame {i}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn autoflow_keeps_the_frame_the_user_drew() {
    let dir = std::env::temp_dir().join(format!("dc-place-drawn-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.txt");
    std::fs::write(&path, vec!["Lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(12); 30].join("\n")).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 1, "columns": 2, "gutter": 18, "margins": 54})).unwrap();
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "rect": [100, 100, 400, 300], "autoflow": true})).unwrap();
    assert_eq!(r["overset"], false, "{r}");
    let d = &s.doc().unwrap().doc;
    let frames = &d.story(StoryId(r["story"].as_u64().unwrap())).unwrap().frames;
    assert_eq!(d.item(frames[0]).unwrap().bounds(), Rect::new(100.0, 100.0, 400.0, 300.0));
    let cols = d.page(1).unwrap().column_rects();
    assert_eq!(d.page_of_item(frames[1]), Some(1));
    assert_eq!(d.item(frames[1]).unwrap().bounds(), cols[0]);
    assert_eq!(d.item(frames[2]).unwrap().bounds(), cols[1]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A facing-pages document with two columns, its inside margin wider than the outside one, so
/// left and right pages have their columns in different places. A graphic frame sits on the
/// page `marker` (0-based). Returns the session and the marker's id.
fn facing_document(pages: usize, marker: usize) -> (Session, u64) {
    let mut s = Session::new();
    let margins = json!({"top": 54, "bottom": 54, "inside": 72, "outside": 36});
    s.execute("file.new", &json!({"preset": "Letter", "pages": pages, "facingPages": true, "columns": 2, "gutter": 18, "margins": margins})).unwrap();
    let d = &s.doc().unwrap().doc;
    let (si, _) = d.page_loc(marker).unwrap();
    let m = d.page(marker).unwrap().margin_rect();
    let rect = [m.x0 + 20.0, m.y0 + 20.0, m.x0 + 120.0, m.y0 + 120.0];
    let id = s.execute("frame.create", &json!({"rect": rect, "spread": si, "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    // Selected, an empty frame would take the placed text.
    s.execute("edit.deselectAll", &json!({})).unwrap();
    (s, id)
}

/// Every frame of the story on the column of its page, the story running through the pages in
/// order, two frames a page.
fn assert_frames_in_columns(d: &Document, frames: &[designcraft_doc::ItemId]) {
    for (i, f) in frames.iter().enumerate() {
        let page = d.page_of_item(*f).unwrap();
        assert_eq!(page, i / 2, "frame {i}");
        assert_eq!(d.item(*f).unwrap().bounds(), d.page(page).unwrap().column_rects()[i % 2], "frame {i}");
    }
}

#[test]
fn autoflow_fills_the_pages_that_follow_before_adding_any() {
    // Gap 26: autoflow inserted pages after the first frame's page, in front of the empty
    // pages the document already had. InDesign threads frames on those first.
    let dir = std::env::temp_dir().join(format!("dc-place-following-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.txt");
    std::fs::write(&path, vec!["Lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(12); 24].join("\n")).unwrap();
    let (mut s, marker) = facing_document(6, 2);
    let ids: Vec<_> = (0..6).map(|i| s.doc().unwrap().doc.page(i).unwrap().id).collect();
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "page": 1, "autoflow": true})).unwrap();
    assert_eq!(r["overset"], false, "{r}");
    assert_eq!(r["pagesAdded"], 0, "{r}");
    let d = &s.doc().unwrap().doc;
    assert_eq!((0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>(), ids);
    let sid = StoryId(r["story"].as_u64().unwrap());
    let frames = d.story(sid).unwrap().frames.clone();
    // Past page 3, which holds the marker: frames go on a page whatever else it holds.
    assert!(d.page_of_item(*frames.last().unwrap()).unwrap() > 2, "{} frames", frames.len());
    assert_frames_in_columns(d, &frames);
    // The text ends before the document does: no empty frame after it.
    let cs = designcraft_compose::compose_story(d, sid, &Default::default());
    assert!(frames.iter().all(|f| cs.frame(*f).is_some_and(|ft| !ft.range.is_empty())));
    assert!(d.page_of_item(*frames.last().unwrap()).unwrap() < 5);
    assert_eq!(d.page_of_item(designcraft_doc::ItemId(marker)), Some(2));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn autoflow_adds_pages_at_the_end_of_the_document() {
    let dir = std::env::temp_dir().join(format!("dc-place-end-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.txt");
    std::fs::write(&path, vec!["Lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(12); 60].join("\n")).unwrap();
    let (mut s, marker) = facing_document(3, 2);
    let ids: Vec<_> = (0..3).map(|i| s.doc().unwrap().doc.page(i).unwrap().id).collect();
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "page": 1, "autoflow": true})).unwrap();
    assert_eq!(r["overset"], false, "{r}");
    let d = &s.doc().unwrap().doc;
    assert!(d.page_count() > 4, "{r}");
    assert_eq!(r["pagesAdded"].as_u64(), Some(d.page_count() as u64 - 3), "{r}");
    // The document's own pages come first, the added ones after the last of them.
    assert_eq!((0..3).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>(), ids);
    assert_eq!(d.page_of_item(designcraft_doc::ItemId(marker)), Some(2));
    let frames = d.story(StoryId(r["story"].as_u64().unwrap())).unwrap().frames.clone();
    assert_frames_in_columns(d, &frames);
    assert_eq!(d.page_of_item(*frames.last().unwrap()), Some(d.page_count() - 1));
    // One undo step takes the frames, the pages and the story away.
    s.execute("edit.undo", &json!({})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!((0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>(), ids);
    assert!(d.story(StoryId(r["story"].as_u64().unwrap())).is_none());
    assert_eq!(d.spreads.iter().map(|sp| sp.items.len()).sum::<usize>(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn autoflow_fills_every_column_of_a_following_page() {
    // A first frame across the whole live area holds twice what a column does, so autoflow
    // asks for half the frames it needs. Asked page by page, it left the later columns of a
    // page out of the thread and went on to the next page.
    let dir = std::env::temp_dir().join(format!("dc-place-under-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.txt");
    std::fs::write(&path, vec!["Lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(12); 30].join("\n")).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 6, "facingPages": false, "columns": 2, "gutter": 18, "margins": 54})).unwrap();
    let m = s.doc().unwrap().doc.page(0).unwrap().margin_rect();
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "rect": [m.x0, m.y0, m.x1, m.y1], "autoflow": true})).unwrap();
    assert_eq!(r["overset"], false, "{r}");
    assert_eq!(r["pagesAdded"], 0, "{r}");
    let d = &s.doc().unwrap().doc;
    let frames = &d.story(StoryId(r["story"].as_u64().unwrap())).unwrap().frames;
    assert_eq!(d.item(frames[0]).unwrap().bounds(), m);
    assert!(d.page_of_item(*frames.last().unwrap()).unwrap() >= 3, "{} frames", frames.len());
    for (k, f) in frames[1..].iter().enumerate() {
        let page = d.page_of_item(*f).unwrap();
        assert_eq!(page, 1 + k / 2, "frame {}", k + 1);
        assert_eq!(d.item(*f).unwrap().bounds(), d.page(page).unwrap().column_rects()[k % 2], "frame {}", k + 1);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn autoflow_leaves_no_empty_frame_on_the_pages_that_follow() {
    // A small first frame makes autoflow ask for more frames than the columns need; the ones
    // it set on the following pages past the end of the text go again, the pages stay.
    let dir = std::env::temp_dir().join(format!("dc-place-small-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.txt");
    std::fs::write(&path, vec!["Lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(12); 12].join("\n")).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 8, "facingPages": false, "margins": 54})).unwrap();
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "rect": [100, 100, 200, 130], "autoflow": true})).unwrap();
    assert_eq!(r["overset"], false, "{r}");
    assert_eq!(r["pagesAdded"], 0, "{r}");
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.page_count(), 8);
    let sid = StoryId(r["story"].as_u64().unwrap());
    let frames = &d.story(sid).unwrap().frames;
    assert!(frames.len() >= 2, "{r}");
    let cs = designcraft_compose::compose_story(d, sid, &Default::default());
    assert!(frames.iter().all(|f| cs.frame(*f).is_some_and(|ft| !ft.range.is_empty())), "{} frames", frames.len());
    assert_eq!(d.spreads.iter().map(|sp| sp.items.len()).sum::<usize>(), frames.len());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn autoflow_adds_only_the_pages_breaks_ask_for() {
    // Regression (#262): a frame a break ends early made autoflow take it for a frame that
    // holds a few characters, and add a page per few characters left (33 for this text).
    let dir = std::env::temp_dir().join(format!("dc-place-breaks-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, rtf, pages) in [
        ("lead.rtf", r"{\rtf1 \page\par A Short Heading\par First short paragraph.\par Second short paragraph.\par}", 2),
        ("each.rtf", r"{\rtf1 One\par\page\par Two\par\page\par Three\par\page\par Four\par}", 4),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, rtf).unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "autoflow": true})).unwrap();
        assert_eq!(r["overset"], false, "{name}: {r}");
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.page_count(), pages, "{name}: {r}");
        assert_eq!(d.story(StoryId(r["story"].as_u64().unwrap())).unwrap().frames.len(), pages, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn autoflow_adds_the_pages_odd_and_even_page_breaks_ask_for() {
    // From page 1, an odd page break needs pages 2 and 3 (2 stays empty), an even one page 2.
    // A frame such a break ends early holds few characters; taken for a full frame, it made
    // autoflow add a page per few characters left.
    use designcraft_doc::{EVEN_PAGE_BREAK, ODD_PAGE_BREAK, build::NewDocument};
    for (brk, added) in [(ODD_PAGE_BREAK, 2), (EVEN_PAGE_BREAK, 1)] {
        let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, primary_text_frame: true, ..Default::default() });
        let sid = d.settings.primary_story.unwrap();
        d.story_mut(sid).unwrap().insert(
            0,
            &format!(
                "a{brk}
{}",
                "word ".repeat(200)
            ),
        );
        assert_eq!(autoflow(&mut d, sid, 50, "file.place", false).unwrap(), added, "{brk:?}");
        assert_eq!(d.page_count(), added + 1, "{brk:?}");
        assert_eq!(designcraft_compose::compose_story(&d, sid, &Default::default()).overset_at, None, "{brk:?}");
    }
}

#[test]
fn autoflow_sizes_no_frame_by_one_a_start_option_ends_early() {
    // Regression (#1209): the title frame a start option ends early isn't a frame's worth of text.
    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let para = |style: &str, text: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#);
    let body = [para("Title", "Front"), para("Chapter", "Chapter one"), para("Body", "lorem ipsum dolor sit amet ".repeat(60).trim())].concat();
    let styles: String = ["Title", "Chapter", "Body"]
        .iter()
        .map(|s| format!(r#"<w:style w:type="paragraph" w:styleId="{s}"><w:name w:val="{s}"/></w:style>"#))
        .collect();
    let docx =
        super::word_package(&format!(r#"<w:document {W}><w:body>{body}</w:body></w:document>"#), &format!(r#"<w:styles {W}>{styles}</w:styles>"#));
    for (start, pages) in [("nextOddPage", 5), ("nextEvenPage", 4)] {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Chapter", "para": {"startParagraph": start}})).unwrap();
        let ids = s.doc().unwrap().doc.next_id;
        let r = s
            .execute("file.place", &json!({"base64": super::super::file::base64_encode(&docx), "name": "front.docx", "page": 3, "autoflow": true}))
            .unwrap();
        assert_eq!(r["overset"], false, "{start}: {r}");
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.page_count(), pages, "{start}: {r}");
        // A few ids per page it keeps, not hundreds for pages it builds and removes.
        assert!(d.next_id - ids < 100, "{start}: {} ids", d.next_id - ids);
    }
}

#[test]
fn autoflow_looks_past_a_deleted_paragraph_for_the_start_option() {
    // The title frame ends before a tracked deletion; the chapter after it starts on an odd page.
    use designcraft_doc::{ChangeMark, build::NewDocument};
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, primary_text_frame: true, ..Default::default() });
    let sid = d.settings.primary_story.unwrap();
    let st = d.story_mut(sid).unwrap();
    st.insert(0, &format!("Front\nGone\nChapter one\n{}", "lorem ipsum dolor sit amet ".repeat(400).trim()));
    st.paras[2].para.start_paragraph = Some(StartParagraph::NextOddPage);
    st.format_chars(6..11, |f| f.over.change = Some(ChangeMark::Deleted));
    let ids = d.next_id;
    assert_eq!(autoflow(&mut d, sid, 2000, "file.place", false).unwrap(), 4);
    assert_eq!(designcraft_compose::compose_story(&d, sid, &Default::default()).overset_at, None);
    assert!(d.next_id - ids < 100, "{} ids", d.next_id - ids);
}

#[test]
fn autoflow_asks_for_every_frame_the_start_options_ask_for_at_once() {
    // A paragraph per page: no frame sets a fill rate, yet one round shouldn't add one frame.
    use designcraft_doc::build::NewDocument;
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, primary_text_frame: true, ..Default::default() });
    let sid = d.settings.primary_story.unwrap();
    let st = d.story_mut(sid).unwrap();
    st.insert(0, (0..200).map(|i| format!("Chapter {i}\n")).collect::<String>().trim_end());
    for p in &mut st.paras {
        p.para.start_paragraph = Some(StartParagraph::NextPage);
    }
    let ids = d.next_id;
    assert_eq!(autoflow(&mut d, sid, 2000, "file.place", false).unwrap(), 199);
    assert_eq!(designcraft_compose::compose_story(&d, sid, &Default::default()).overset_at, None);
    assert!(d.next_id - ids < 2000, "{} ids", d.next_id - ids);
}

#[test]
fn autoflow_asks_no_frame_for_a_deleted_or_hidden_break() {
    // Composing skips breaks in the overset text that tracked changes delete or a condition hides.
    use designcraft_doc::{ChangeMark, Condition, PAGE_BREAK, build::NewDocument};
    for hide in [false, true] {
        let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, primary_text_frame: true, ..Default::default() });
        d.conditions.push(Condition { name: "Hidden".into(), color: [0, 0, 0], visible: false });
        let sid = d.settings.primary_story.unwrap();
        let st = d.story_mut(sid).unwrap();
        let body = "lorem ipsum dolor sit amet ".repeat(300);
        let gone = format!("x{PAGE_BREAK}\n").repeat(200);
        st.insert(0, &format!("{}\n{gone}{}", body.trim(), body.trim()));
        let at = body.trim().len() + 1;
        if hide {
            for (i, _) in gone.match_indices(PAGE_BREAK) {
                st.format_chars(at + i..at + i + PAGE_BREAK.len_utf8(), |f| f.over.conditions = Some(vec!["Hidden".into()]));
            }
        } else {
            st.format_chars(at..at + gone.len(), |f| f.over.change = Some(ChangeMark::Deleted));
        }
        let ids = d.next_id;
        autoflow(&mut d, sid, 2000, "file.place", false).unwrap();
        assert_eq!(designcraft_compose::compose_story(&d, sid, &Default::default()).overset_at, None, "hide {hide}");
        assert!(d.next_id - ids < 100, "hide {hide}: {} pages, {} ids", d.page_count(), d.next_id - ids);
    }
}

#[test]
fn autoflow_counts_a_break_and_the_start_option_it_meets_once() {
    // Each chapter ends in a page break and starts on the next page: one new page each, not two.
    use designcraft_doc::{PAGE_BREAK, build::NewDocument};
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, primary_text_frame: true, ..Default::default() });
    let sid = d.settings.primary_story.unwrap();
    let st = d.story_mut(sid).unwrap();
    st.insert(0, (0..200).map(|i| format!("Chapter {i}{PAGE_BREAK}\n")).collect::<String>().trim_end());
    for p in &mut st.paras {
        p.para.start_paragraph = Some(StartParagraph::NextPage);
    }
    let ids = d.next_id;
    assert_eq!(autoflow(&mut d, sid, 2000, "file.place", false).unwrap(), 199);
    assert_eq!(designcraft_compose::compose_story(&d, sid, &Default::default()).overset_at, None);
    assert!(d.next_id - ids < 2000, "{} ids", d.next_id - ids);
}

/// Placing a Word file's footnotes follows the placement's style choices, as its body does: a
/// mapped style (Customize Style Import) is the document's style in the footnotes too, and Remove
/// Styles and Formatting clears the footnotes' styles and formatting.
#[test]
fn word_footnotes_follow_style_mapping_and_remove_styles() {
    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let styles = format!(
        r#"<w:styles {W}><w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
           <w:style w:type="paragraph" w:styleId="FootnoteText"><w:name w:val="footnote text"/></w:style></w:styles>"#
    );
    let document =
        format!(r#"<w:document {W}><w:body><w:p><w:r><w:t>Body</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p></w:body></w:document>"#);
    let footnotes = format!(
        r#"<w:footnotes {W}><w:footnote w:id="1"><w:p><w:pPr><w:pStyle w:val="FootnoteText"/></w:pPr>
           <w:r><w:footnoteRef/></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>Note</w:t></w:r></w:p></w:footnote></w:footnotes>"#
    );
    let b64 = super::super::file::base64_encode(&super::word_package_with_footnotes(&document, &styles, &footnotes));
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Notes"})).unwrap();
    let note = |s: &Session, r: &Value| s.doc().unwrap().doc.story(StoryId(r["story"].as_u64().unwrap())).unwrap().notes[0].text.clone();

    let r = s.execute("file.place", &json!({"base64": b64, "name": "a.docx", "styleMap": {"Footnote Text": "Notes"}})).unwrap();
    assert_eq!(note(&s, &r).paras[0].style, "Notes", "the footnote takes the mapped style");
    assert!(s.doc().unwrap().doc.styles.para("Footnote Text").is_none(), "a mapped style isn't imported");

    let r = s.execute("file.place", &json!({"base64": b64, "name": "a.docx", "removeStyles": true, "rect": [72, 400, 300, 500]})).unwrap();
    let n = note(&s, &r);
    assert_eq!(n.paras[0].style, designcraft_doc::story::BASIC_PARAGRAPH, "Remove Styles clears the footnote's style");
    assert_eq!(n.format_after(0).over.font_style, None, "and its local formatting");
}

/// Placing a Word file with footnotes into a document that has none makes the footnotes' style the
/// document's footnote paragraph style, so one style controls the book's footnotes. A style the
/// document already has is kept, and a file without footnotes changes nothing.
#[test]
fn word_footnote_style_becomes_the_footnote_options_style() {
    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let styles = format!(
        r#"<w:styles {W}><w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
           <w:style w:type="paragraph" w:styleId="FootnoteText"><w:name w:val="footnote text"/></w:style></w:styles>"#
    );
    let body = |notes: bool| {
        let r = if notes { r#"<w:r><w:footnoteReference w:id="1"/></w:r>"# } else { "" };
        format!(r#"<w:document {W}><w:body><w:p><w:r><w:t>Body</w:t></w:r>{r}</w:p></w:body></w:document>"#)
    };
    let footnotes = format!(
        r#"<w:footnotes {W}><w:footnote w:id="1"><w:p><w:pPr><w:pStyle w:val="FootnoteText"/></w:pPr>
           <w:r><w:footnoteRef/></w:r><w:r><w:t>Note</w:t></w:r></w:p></w:footnote></w:footnotes>"#
    );
    let b64 = |notes: bool| {
        super::super::file::base64_encode(&super::word_package_with_footnotes(&body(notes), &styles, if notes { &footnotes } else { "" }))
    };
    let basic = designcraft_doc::story::BASIC_PARAGRAPH;
    let opt = |s: &Session| s.doc().unwrap().doc.footnote_options.para_style.clone();

    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("file.place", &json!({"base64": b64(false), "name": "a.docx"})).unwrap();
    assert_eq!(opt(&s), basic, "no footnotes: nothing changes");
    assert_eq!(s.doc().unwrap().doc.story(StoryId(r["story"].as_u64().unwrap())).unwrap().paras[0].style, "Normal");

    let r = s.execute("file.place", &json!({"base64": b64(true), "name": "a.docx", "rect": [72, 400, 300, 500]})).unwrap();
    assert_eq!(opt(&s), "Footnote Text");
    let st = s.doc().unwrap().doc.story(StoryId(r["story"].as_u64().unwrap())).unwrap().clone();
    assert_eq!(st.notes[0].text.paras[0].style, "Footnote Text");
    assert_ne!(st.paras[0].style, "Footnote Text", "the body keeps its own style");

    // A footnote without a style of its own has the body's default one: not a footnote style.
    let plain = footnotes.replace(r#"<w:pPr><w:pStyle w:val="FootnoteText"/></w:pPr>"#, "");
    let nostyle = super::super::file::base64_encode(&super::word_package_with_footnotes(&body(true), &styles, &plain));
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.place", &json!({"base64": nostyle, "name": "a.docx"})).unwrap();
    assert_eq!(opt(&s), basic, "a footnote in the body's style adopts nothing");

    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Notes"})).unwrap();
    s.execute("footnote.options", &json!({"paraStyle": "Notes"})).unwrap();
    s.execute("file.place", &json!({"base64": b64(true), "name": "a.docx"})).unwrap();
    assert_eq!(opt(&s), "Notes", "a configured footnote style is respected");
}

/// The footnote style is the first footnote paragraph with one, not just the first footnote's
/// first paragraph: an earlier footnote (or paragraph) in the body's style doesn't hide it.
#[test]
fn word_footnote_style_skips_notes_without_a_footnote_style() {
    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let styles = format!(
        r#"<w:styles {W}><w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
           <w:style w:type="paragraph" w:styleId="FootnoteText"><w:name w:val="footnote text"/></w:style></w:styles>"#
    );
    let body = format!(
        r#"<w:document {W}><w:body><w:p><w:r><w:t>Body</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r>
           <w:r><w:footnoteReference w:id="2"/></w:r></w:p></w:body></w:document>"#
    );
    let plain = r#"<w:p><w:r><w:t>Plain</w:t></w:r></w:p>"#;
    let styled = r#"<w:p><w:pPr><w:pStyle w:val="FootnoteText"/></w:pPr><w:r><w:t>Styled</w:t></w:r></w:p>"#;
    let adopted = |first: &str, second: &str| {
        let notes = format!(r#"<w:footnotes {W}><w:footnote w:id="1">{first}</w:footnote><w:footnote w:id="2">{second}</w:footnote></w:footnotes>"#);
        let b64 = super::super::file::base64_encode(&super::word_package_with_footnotes(&body, &styles, &notes));
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.place", &json!({"base64": b64, "name": "a.docx"})).unwrap();
        s.doc().unwrap().doc.footnote_options.para_style.clone()
    };
    assert_eq!(adopted(plain, styled), "Footnote Text", "a later footnote's style is found");
    assert_eq!(adopted("<w:p/>", styled), "Footnote Text", "after an empty footnote");
    assert_eq!(adopted(&format!("{plain}{styled}"), plain), "Footnote Text", "a later paragraph of the first footnote");
    assert_eq!(adopted(plain, plain), designcraft_doc::story::BASIC_PARAGRAPH, "none has one: nothing is adopted");
}

/// A file whose Normal is customized and whose body paragraphs all name a style: a footnote
/// without a style takes Normal (the file's default), which no body paragraph uses, so the body
/// check doesn't catch it. It is still not a footnote style: a later styled footnote's is.
#[test]
fn word_footnote_style_skips_the_files_default_style() {
    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let styles = format!(
        r#"<w:styles {W}><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:jc w:val="both"/></w:pPr></w:style>
           <w:style w:type="paragraph" w:styleId="BodyText"><w:name w:val="Body Text"/></w:style>
           <w:style w:type="paragraph" w:styleId="FootnoteText"><w:name w:val="footnote text"/></w:style></w:styles>"#
    );
    let body = format!(
        r#"<w:document {W}><w:body><w:p><w:pPr><w:pStyle w:val="BodyText"/></w:pPr><w:r><w:t>Body</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r>
           <w:r><w:footnoteReference w:id="2"/></w:r></w:p></w:body></w:document>"#
    );
    let plain = r#"<w:p><w:r><w:t>Plain</w:t></w:r></w:p>"#;
    let styled = r#"<w:p><w:pPr><w:pStyle w:val="FootnoteText"/></w:pPr><w:r><w:t>Styled</w:t></w:r></w:p>"#;
    let adopted = |first: &str, second: &str, map: Value| {
        let notes = format!(r#"<w:footnotes {W}><w:footnote w:id="1">{first}</w:footnote><w:footnote w:id="2">{second}</w:footnote></w:footnotes>"#);
        let b64 = super::super::file::base64_encode(&super::word_package_with_footnotes(&body, &styles, &notes));
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.place", &json!({"base64": b64, "name": "a.docx", "styleMap": map})).unwrap();
        s.doc().unwrap().doc.footnote_options.para_style.clone()
    };
    assert_eq!(adopted(plain, styled, json!({})), "Footnote Text");
    assert_eq!(adopted("<w:p/>", styled, json!({})), "Footnote Text");
    assert_eq!(adopted(plain, plain, json!({})), designcraft_doc::story::BASIC_PARAGRAPH, "only the default: nothing is adopted");
    // The default style mapped to another one is still the default.
    assert_eq!(adopted(plain, styled, json!({"Normal": "Basic Paragraph"})), "Footnote Text");
}

/// A Word file with two numbered lists (numIds 1 and 2) and `body` in its document.
fn numbered_word_file(body: &str) -> Vec<u8> {
    use std::io::Write;
    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let numbering = format!(
        r#"<w:numbering {W}>
          <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>
          <w:abstractNum w:abstractNumId="2"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>
          <w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
          <w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>
        </w:numbering>"#
    );
    let document = format!(r#"<w:document {W}><w:body>{body}</w:body></w:document>"#);
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    for (n, c) in [
        ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_string()),
        ("word/_rels/document.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>"#.to_string()),
        ("word/document.xml", document),
        ("word/numbering.xml", numbering),
    ] {
        w.start_file(n, o).unwrap();
        w.write_all(c.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// A Word paragraph in list `num`, empty when `text` is.
fn word_item(num: &str, text: &str) -> String {
    let run = if text.is_empty() { String::new() } else { format!("<w:r><w:t>{text}</w:t></w:r>") };
    format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{num}"/></w:numPr></w:pPr>{run}</w:p>"#)
}

/// The labels of the lines a Word file autoflowed from the first page composes to: the generated
/// glyphs at each line's start.
fn placed_word_labels(bytes: &[u8]) -> Vec<String> {
    let mut s = crate::Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(bytes), "name": "lists.docx", "page": 1, "autoflow": true})).unwrap();
    let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
    let d = s.doc().unwrap().doc.clone();
    let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
    cs.frames
        .iter()
        .flat_map(|f| &f.lines)
        .map(|l| l.glyphs.iter().take_while(|g| g.len == 0).filter(|g| g.visible).map(|g| g.rendered_char).collect())
        .collect()
}

/// A Word file whose numbered lists are separated by a plain paragraph is numbered as Word numbers
/// it once composed (#3732): a new list starts at 1, and the first list carries on after it,
/// counting the empty items Word numbers.
#[test]
fn word_lists_after_a_plain_paragraph_compose_with_their_own_numbers() {
    // Word numbers the empty item (3.), which the paragraph after it replaces in the story.
    let body = [
        word_item("1", "a"),
        word_item("1", "b"),
        word_item("1", ""),
        "<w:p><w:r><w:t>Between</w:t></w:r></w:p>".to_string(),
        word_item("2", "c"),
        word_item("1", "d"),
        word_item("1", ""),
        word_item("1", "e"),
    ]
    .concat();
    assert_eq!(placed_word_labels(&numbered_word_file(&body)), ["1.", "2.", "", "1.", "4.", "6."]);
}

/// Word numbers an empty item that a table follows or that starts the story, which composition
/// doesn't number: the item after it still composes with the number after the empty one (#3732).
#[test]
fn word_items_after_an_empty_item_before_a_table_or_at_the_start_keep_their_numbers() {
    let table = "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
    let body = [word_item("1", "a"), word_item("1", "b"), word_item("1", ""), table.to_string(), word_item("1", "c")].concat();
    // The table's line has no label.
    assert_eq!(placed_word_labels(&numbered_word_file(&body)), ["1.", "2.", "", "4."]);

    let body = [word_item("1", ""), word_item("1", "a"), word_item("1", "b")].concat();
    // The empty first paragraph stays, with no number.
    assert_eq!(placed_word_labels(&numbered_word_file(&body)), ["", "2.", "3."]);
}

/// Word gives an item with a page break inside it one number; the story ends the paragraph at the
/// break, and the part after it carries no number of its own, so the next item keeps Word's (#3732).
#[test]
fn word_item_with_a_page_break_inside_keeps_one_number() {
    let broken = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>A</w:t><w:br w:type="page"/><w:t>continued</w:t></w:r></w:p>"#;
    let body = [broken.to_string(), "<w:p><w:r><w:t>Between</w:t></w:r></w:p>".to_string(), word_item("1", "b")].concat();
    // The continued part and the plain paragraph have no label.
    assert_eq!(placed_word_labels(&numbered_word_file(&body)), ["1.", "", "", "2."]);
}

#[test]
fn place_text_with_load_cursor_click_and_drag_placement() {
    use designcraft_doc::Content;
    use designcraft_tools::{Cursor, Mods, PointerEvent, PointerKind};

    let dir = std::env::temp_dir().join(format!("dc-place-cursor-text-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let txt_path = dir.join("story.txt");
    std::fs::write(&txt_path, "Loaded cursor text\nSecond line").unwrap();

    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 1, "columns": 2, "gutter": 18, "margins": 36})).unwrap();
    let v = crate::ViewInfo::at_zoom(1.0);

    // 1. Nothing selected: loads cursor without creating a frame yet, and sets placeGun.
    let res = s.execute("file.place", &json!({"path": txt_path.to_string_lossy(), "loadCursor": true, "link": true})).unwrap();
    assert_eq!(res["loaded"], true);
    assert_eq!(res["kind"], "text");
    assert_eq!(s.tool_id(), "placeGun");
    assert!(s.doc().unwrap().doc.spreads[0].items.is_empty());
    assert_eq!(s.cursor(designcraft_geom::Point::new(100.0, 100.0), Mods::default(), v), Cursor::LoadedText);

    // Click on page creates a column-width text frame and preserves link.
    let col0 = s.doc().unwrap().doc.page(0).unwrap().column_rects()[0];
    let pt = s.layout().to_canvas(SpreadRef::Doc(0), designcraft_geom::Point::new(col0.x0 + 10.0, 120.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, pt.x, pt.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, pt.x, pt.y), v).unwrap();
    assert!(s.loaded.is_none());
    assert_eq!(s.tool_id(), "selection");
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.spreads[0].items.len(), 1);
    let created = &d.spreads[0].items[0];
    assert_eq!(created.bounds(), Rect::new(col0.x0, 120.0, col0.x1, col0.y1));
    let Content::Text(tf) = &created.content else { panic!("expected text frame") };
    let st = d.story(tf.story).unwrap();
    assert_eq!(st.text, "Loaded cursor text\nSecond line");
    assert!(st.file_link.is_some(), "link preserved through cursor drop");

    // 2. Drag previews and creates a frame of the drawn size.
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let b64 = crate::cmd::base64_encode(b"Dragged story");
    s.execute("file.place", &json!({"base64": b64, "name": "drag.txt", "loadCursor": true})).unwrap();
    let p0 = s.layout().to_canvas(SpreadRef::Doc(0), designcraft_geom::Point::new(320.0, 100.0));
    let p1 = s.layout().to_canvas(SpreadRef::Doc(0), designcraft_geom::Point::new(500.0, 220.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, p1.x, p1.y), v).unwrap();
    let preview = s
        .overlays(v)
        .into_iter()
        .find_map(|o| match o {
            designcraft_tools::Overlay::Marquee(r) => Some(r),
            _ => None,
        })
        .expect("drag preview marquee");
    s.pointer(&PointerEvent::new(PointerKind::Up, p1.x, p1.y), v).unwrap();
    let dragged = s.doc().unwrap().doc.spreads[0].items.last().unwrap();
    let shown = s.layout().xf(SpreadRef::Doc(0)).inverse().transform_rect_bbox(preview);
    assert_eq!(dragged.bounds(), shown);

    let v_nosnap = crate::ViewInfo { snap: designcraft_tools::SnapView::OFF, ..v };
    s.execute("edit.deselectAll", &json!({})).unwrap();
    s.execute("file.place", &json!({"base64": b64, "name": "drag2.txt", "loadCursor": true})).unwrap();
    let p2 = s.layout().to_canvas(SpreadRef::Doc(0), designcraft_geom::Point::new(320.0, 260.0));
    let p3 = s.layout().to_canvas(SpreadRef::Doc(0), designcraft_geom::Point::new(500.0, 380.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, p2.x, p2.y), v_nosnap).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, p3.x, p3.y), v_nosnap).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, p3.x, p3.y), v_nosnap).unwrap();
    let dragged2 = s.doc().unwrap().doc.spreads[0].items.last().unwrap();
    assert_eq!(dragged2.bounds(), Rect::new(320.0, 260.0, 500.0, 380.0));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn place_text_with_load_cursor_targets_and_docx_autoflow() {
    use designcraft_doc::{Content, ItemId};
    use designcraft_tools::{PointerEvent, PointerKind};

    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 1, "columns": 2, "gutter": 18, "margins": 36})).unwrap();
    let v = crate::ViewInfo::at_zoom(1.0);

    // 1. Drop into an existing unassigned frame, and reject locked / graphic frames without advancing cursor.
    let target = ItemId(s.execute("frame.create", &json!({"rect": [50, 500, 250, 620], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap());
    let locked = ItemId(s.execute("frame.create", &json!({"rect": [300, 500, 450, 620], "content": "text"})).unwrap()["id"].as_u64().unwrap());
    s.execute("object.lock", &json!({"ids": [locked.0]})).unwrap();
    let graphic = ItemId(s.execute("frame.create", &json!({"rect": [50, 640, 150, 720], "content": "graphic"})).unwrap()["id"].as_u64().unwrap());
    let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![200; 64] }.to_png();
    s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&png), "name": "g.png", "frame": graphic.0})).unwrap();
    s.execute("edit.deselectAll", &json!({})).unwrap();

    s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(b"Into existing"), "name": "in.txt", "loadCursor": true})).unwrap();
    assert!(s.execute("place.drop", &json!({"frame": locked.0})).is_err());
    assert!(s.execute("place.drop", &json!({"frame": graphic.0})).is_err());
    assert!(s.loaded.is_some(), "failed drop does not advance cursor");

    let click_target = s.layout().to_canvas(SpreadRef::Doc(0), designcraft_geom::Point::new(100.0, 550.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, click_target.x, click_target.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, click_target.x, click_target.y), v).unwrap();
    assert!(s.loaded.is_none());
    let Content::Text(tf) = &s.doc().unwrap().doc.item(target).unwrap().content else { panic!("expected text") };
    assert_eq!(s.doc().unwrap().doc.story(tf.story).unwrap().text, "Into existing");

    // 2. Selected unassigned/text frame or caret still places immediately; selected graphic frame loads cursor.
    s.execute("selection.set", &json!({"ids": [graphic.0]})).unwrap();
    s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(b"Deferred"), "name": "g.txt", "loadCursor": true})).unwrap();
    assert!(s.loaded.is_some(), "graphic frame selection defers text to cursor");
    s.execute("place.cancel", &json!({})).unwrap();

    s.execute("selection.set", &json!({"ids": [target.0]})).unwrap();
    s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(b"Replaced selected"), "name": "s.txt", "loadCursor": true})).unwrap();
    assert!(s.loaded.is_none(), "selected text frame fills immediately");
    let target_story = match &s.doc().unwrap().doc.item(target).unwrap().content {
        Content::Text(tf) => tf.story,
        _ => panic!("expected text"),
    };
    assert_eq!(s.doc().unwrap().doc.story(target_story).unwrap().text, "Replaced selected");

    s.execute("text.select", &json!({"story": target_story.0, "anchor": 8, "focus": 8})).unwrap();
    s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(b" inside"), "name": "c.txt", "loadCursor": true})).unwrap();
    assert!(s.loaded.is_none(), "caret inserts immediately");
    assert_eq!(s.doc().unwrap().doc.story(target_story).unwrap().text, "Replaced inside selected");

    // 3. DOCX styles, styleMap, styleConflicts, and Shift autoflow work across load/drop; Undo removes dropped items.
    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let styles = format!(
        r#"<w:styles {W}><w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/></w:style>
        <w:style w:type="paragraph" w:styleId="Body"><w:name w:val="Body"/></w:style></w:styles>"#
    );
    let body_text = "Word body paragraph ".repeat(30);
    let doc = format!(
        r#"<w:document {W}><w:body><w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Heading</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Body"/></w:pPr><w:r><w:t>{body_text}</w:t></w:r></w:p></w:body></w:document>"#
    );
    let docx_b64 = crate::cmd::base64_encode(&super::word_package(&doc, &styles));
    s.execute("style.paragraph.create", &json!({"name": "Body"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Headline"})).unwrap();
    s.execute("edit.deselectAll", &json!({})).unwrap();
    s.execute(
        "file.place",
        &json!({"base64": docx_b64, "name": "doc.docx", "loadCursor": true, "styleMap": {"Title": "Headline"}, "styleConflicts": "autoRename"}),
    )
    .unwrap();
    assert!(s.loaded.is_some());
    assert!(s.doc().unwrap().doc.styles.para("Body_wrd_1").is_none(), "styles are not imported until drop");

    let items_before = s.doc().unwrap().doc.spreads[0].items.len();
    let drop_res = s.execute("place.drop", &json!({"rect": [36, 260, 180, 320], "autoflow": true})).unwrap();
    assert_eq!(drop_res["overset"], false);
    assert!(s.doc().unwrap().doc.styles.para("Body_wrd_1").is_some());
    let sid = StoryId(drop_res["story"].as_u64().unwrap());
    let st = s.doc().unwrap().doc.story(sid).unwrap();
    assert_eq!(st.paras.iter().map(|p| p.style.as_str()).collect::<Vec<_>>(), ["Headline", "Body_wrd_1"]);
    assert!(st.frames.len() >= 2, "Shift/autoflow threaded frames");

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.spreads[0].items.len(), items_before);
    assert!(s.doc().unwrap().doc.styles.para("Body_wrd_1").is_none());
}

#[test]
fn loaded_text_preview_handles_unicode_markers_and_tables() {
    let mut story = Story::with_text(StoryId(1), "\n\u{E000}\u{E001}\tHello\u{0007} world\n\n", Default::default());
    assert_eq!(super::loaded_text_preview("a.txt", &story), "Hello world");

    // Multi-byte UTF-8 boundary truncation does not panic and appends an ellipsis.
    let long = "é".repeat(300);
    story = Story::with_text(StoryId(1), &long, Default::default());
    let snippet = super::loaded_text_preview("long.txt", &story);
    assert!(snippet.ends_with('…'));
    assert!(snippet.chars().count() <= 241);

    // Exact 240-char line followed by another line checks capacity before pushing '\n'.
    let exact_line = format!("{}\nb", "a".repeat(240));
    story = Story::with_text(StoryId(1), &exact_line, Default::default());
    let snippet = super::loaded_text_preview("exact.txt", &story);
    assert!(snippet.ends_with('…'));
    assert!(!snippet.contains('\n'));
    assert_eq!(snippet.chars().count(), 241);

    // Table-only story falls back to cell text; empty story falls back to file name.
    let mut table_story = Story::new(StoryId(1));
    let cell_story = Story::with_text(StoryId(2), "Cell A", Default::default());
    let mut tbl = designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0);
    tbl.cells[0].text = cell_story;
    table_story.tables.insert(1, std::sync::Arc::new(tbl));
    assert_eq!(super::loaded_text_preview("book.xlsx", &table_story), "Cell A");
    assert_eq!(super::loaded_text_preview("empty.txt", &Story::new(StoryId(1))), "empty.txt");
}

#[test]
fn place_text_drop_rejects_locked_group_ancestor_but_allows_unlocked_group() {
    use designcraft_doc::{Content, ItemId};
    use designcraft_tools::{PointerEvent, PointerKind};

    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter"})).unwrap();
    let v = crate::ViewInfo::at_zoom(1.0);

    let locked_tf = ItemId(
        s.execute("frame.create", &json!({"rect": [50, 50, 200, 150], "content": "text", "text": "Keep me"})).unwrap()["id"].as_u64().unwrap(),
    );
    let sibling1 = ItemId(s.execute("frame.create", &json!({"rect": [220, 50, 260, 90]})).unwrap()["id"].as_u64().unwrap());
    let locked_group = ItemId(s.execute("object.group", &json!({"ids": [locked_tf.0, sibling1.0]})).unwrap()["id"].as_u64().unwrap());
    s.execute("object.lock", &json!({"ids": [locked_group.0]})).unwrap();
    assert!(!s.doc().unwrap().doc.item(locked_tf).unwrap().locked, "child itself stays unlocked");

    let open_tf =
        ItemId(s.execute("frame.create", &json!({"rect": [50, 220, 200, 320], "content": "text", "text": "Old"})).unwrap()["id"].as_u64().unwrap());
    let sibling2 = ItemId(s.execute("frame.create", &json!({"rect": [220, 220, 260, 260]})).unwrap()["id"].as_u64().unwrap());
    let _open_group = s.execute("object.group", &json!({"ids": [open_tf.0, sibling2.0]})).unwrap();
    s.execute("edit.deselectAll", &json!({})).unwrap();

    s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(b"Replacement"), "name": "new.txt", "loadCursor": true})).unwrap();

    // Direct command and canvas click on the text frame inside the locked group both fail without advancing.
    assert!(s.execute("place.drop", &json!({"frame": locked_tf.0})).is_err());
    let p_locked = s.layout().to_canvas(SpreadRef::Doc(0), designcraft_geom::Point::new(100.0, 100.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, p_locked.x, p_locked.y), v).unwrap();
    assert!(s.pointer(&PointerEvent::new(PointerKind::Up, p_locked.x, p_locked.y), v).is_err());
    assert!(s.loaded.is_some(), "cursor stays loaded after locked-ancestor rejection");
    let Content::Text(tf) = &s.doc().unwrap().doc.item(locked_tf).unwrap().content else { panic!("expected text") };
    assert_eq!(s.doc().unwrap().doc.story(tf.story).unwrap().text, "Keep me");

    // Clicking the text frame inside an unlocked group succeeds and advances the cursor.
    let p_open = s.layout().to_canvas(SpreadRef::Doc(0), designcraft_geom::Point::new(100.0, 270.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, p_open.x, p_open.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, p_open.x, p_open.y), v).unwrap();
    assert!(s.loaded.is_none(), "cursor advances after placing into unlocked group");
    let Content::Text(tf) = &s.doc().unwrap().doc.item(open_tf).unwrap().content else { panic!("expected text") };
    assert_eq!(s.doc().unwrap().doc.story(tf.story).unwrap().text, "Replacement");
}

#[test]
fn place_text_drop_drops_deleted_style_map_destination_and_keeps_valid_ones() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Headline"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "KeepBody"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "DropChar"})).unwrap();
    s.execute("style.character.create", &json!({"name": "Headline"})).unwrap();
    s.execute("style.character.create", &json!({"name": "DropChar"})).unwrap();

    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let styles = format!(
        r#"<w:styles {W}><w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/></w:style>
        <w:style w:type="paragraph" w:styleId="Body"><w:name w:val="Body"/></w:style>
        <w:style w:type="character" w:styleId="Emph"><w:name w:val="Emph"/></w:style>
        <w:style w:type="character" w:styleId="Tag"><w:name w:val="Tag"/></w:style></w:styles>"#
    );
    let doc = format!(
        r#"<w:document {W}><w:body><w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:rPr><w:rStyle w:val="Emph"/></w:rPr><w:t>Heading</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Body"/></w:pPr><w:r><w:rPr><w:rStyle w:val="Tag"/></w:rPr><w:t>Copy</w:t></w:r></w:p></w:body></w:document>"#
    );
    let docx_b64 = crate::cmd::base64_encode(&super::word_package(&doc, &styles));
    s.execute(
        "file.place",
        &json!({
            "base64": docx_b64,
            "name": "doc.docx",
            "loadCursor": true,
            "styleMap": {"Title": "Headline", "Body": "KeepBody", "Emph": "Headline", "Tag": "DropChar"}
        }),
    )
    .unwrap();

    // Delete paragraph Headline (while character Headline remains) and character DropChar (while paragraph DropChar remains).
    s.execute("style.paragraph.delete", &json!({"name": "Headline"})).unwrap();
    s.execute("style.character.delete", &json!({"name": "DropChar"})).unwrap();
    let drop_res = s.execute("place.drop", &json!({"rect": [36, 36, 260, 200]})).unwrap();
    let sid = StoryId(drop_res["story"].as_u64().unwrap());
    let d = &s.doc().unwrap().doc;
    let st = d.story(sid).unwrap();
    assert!(d.styles.para("Title").is_some(), "dropped paragraph mapping imports Title instead of referencing deleted Headline");
    assert!(d.styles.para("Headline").is_none());
    assert!(d.styles.char_style("Headline").is_some(), "same-named character style remains intact");
    assert!(d.styles.char_style("Emph").is_none(), "valid character mapping still maps Emph to character Headline");
    assert!(d.styles.char_style("Tag").is_some(), "dropped character mapping imports Tag instead of referencing deleted DropChar");
    assert_eq!(st.paras.iter().map(|p| p.style.as_str()).collect::<Vec<_>>(), ["Title", "KeepBody"]);
    assert_eq!(st.format_after(0).style, "Headline");
    let copy_pos = st.text.find("Copy").unwrap();
    assert_eq!(st.format_after(copy_pos).style, "Tag");
}

#[test]
fn place_text_linked_auto_rename_keeps_separate_para_and_char_choices_on_update() {
    let dir = std::env::temp_dir().join(format!("dc-place-text-link-ns-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("shared.docx");

    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let styles = format!(
        r#"<w:styles {W}><w:style w:type="paragraph" w:styleId="SharedP"><w:name w:val="Shared"/></w:style>
        <w:style w:type="character" w:styleId="SharedC"><w:name w:val="Shared"/></w:style></w:styles>"#
    );
    let make_docx = |body: &str| {
        let doc = format!(
            r#"<w:document {W}><w:body><w:p><w:pPr><w:pStyle w:val="SharedP"/></w:pPr><w:r><w:rPr><w:rStyle w:val="SharedC"/></w:rPr><w:t>{body}</w:t></w:r></w:p></w:body></w:document>"#
        );
        super::word_package(&doc, &styles)
    };
    std::fs::write(&path, make_docx("First draft")).unwrap();

    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter"})).unwrap();
    // Pre-populate paragraph Shared and Shared_wrd_1 plus character Shared so Auto Rename picks
    // Shared_wrd_2 for the paragraph style and Shared_wrd_1 for the character style.
    s.execute("style.paragraph.create", &json!({"name": "Shared"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Shared_wrd_1"})).unwrap();
    s.execute("style.character.create", &json!({"name": "Shared"})).unwrap();

    s.execute(
        "file.place",
        &json!({
            "path": path.to_string_lossy(),
            "loadCursor": true,
            "link": true,
            "styleConflicts": "autoRename"
        }),
    )
    .unwrap();
    let drop_res = s.execute("place.drop", &json!({"rect": [36, 36, 260, 200]})).unwrap();
    let sid = StoryId(drop_res["story"].as_u64().unwrap());
    let placed = s.doc().unwrap().doc.story(sid).unwrap();
    assert_eq!(placed.paras[0].style, "Shared_wrd_2");
    assert_eq!(placed.format_after(0).style, "Shared_wrd_1");

    // Updating the link must preserve both namespace-specific Auto Rename choices.
    std::fs::write(&path, make_docx("Second draft")).unwrap();
    s.execute("links.update", &json!({})).unwrap();
    let updated = s.doc().unwrap().doc.story(sid).unwrap();
    assert_eq!(updated.text, "Second draft");
    assert_eq!(updated.paras[0].style, "Shared_wrd_2", "paragraph style stays on its own Auto Rename choice");
    assert_eq!(updated.format_after(0).style, "Shared_wrd_1", "character style stays on its own Auto Rename choice");

    // Temporarily removing character Shared while keeping paragraph Shared must not drop the saved character mapping.
    let para_only_styles = format!(r#"<w:styles {W}><w:style w:type="paragraph" w:styleId="SharedP"><w:name w:val="Shared"/></w:style></w:styles>"#);
    let para_only_doc = format!(
        r#"<w:document {W}><w:body><w:p><w:pPr><w:pStyle w:val="SharedP"/></w:pPr><w:r><w:t>No char style</w:t></w:r></w:p></w:body></w:document>"#
    );
    std::fs::write(&path, super::word_package(&para_only_doc, &para_only_styles)).unwrap();
    s.execute("links.update", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().paras[0].style, "Shared_wrd_2");

    // When character Shared returns, reimport reuses Shared_wrd_1 instead of auto-renaming to Shared_wrd_2.
    std::fs::write(&path, make_docx("Third draft")).unwrap();
    s.execute("links.update", &json!({})).unwrap();
    let restored = s.doc().unwrap().doc.story(sid).unwrap();
    assert_eq!(restored.text, "Third draft");
    assert_eq!(restored.paras[0].style, "Shared_wrd_2");
    assert_eq!(restored.format_after(0).style, "Shared_wrd_1");
    assert!(s.doc().unwrap().doc.styles.char_style("Shared_wrd_2").is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn place_text_cursor_tracks_document_owner_across_background_close() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    let doc2_uid = s.doc().unwrap().uid;
    let b64 = crate::cmd::base64_encode(b"Doc 2 text");
    s.execute("file.place", &json!({"base64": b64, "name": "doc2.txt", "loadCursor": true})).unwrap();

    // Closing a background tab preserves doc2 as active and keeps its loaded text cursor usable.
    s.close_document(0);
    assert_eq!(s.doc().unwrap().uid, doc2_uid, "closing a background tab keeps the active document");
    assert!(s.loaded.is_some());
    let res = s.execute("place.drop", &json!({"rect": [36, 36, 200, 120]})).unwrap();
    let sid = StoryId(res["story"].as_u64().unwrap());
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "Doc 2 text");

    // Even if a LoadedText with another document's uid is present, placement refuses and unloads it.
    s.execute("edit.deselectAll", &json!({})).unwrap();
    s.execute("file.place", &json!({"base64": b64, "name": "stale.txt", "loadCursor": true})).unwrap();
    let Some(crate::LoadedPlace::Text(lt)) = s.loaded.as_mut() else {
        panic!("expected loaded text cursor");
    };
    lt.doc_uid = doc2_uid.wrapping_add(999);
    let items_before = s.doc().unwrap().doc.spreads[0].items.len();
    let err = s.execute("place.drop", &json!({"rect": [36, 150, 200, 240]})).unwrap_err().to_string();
    assert!(err.contains("valid for this document"), "{err}");
    assert!(s.loaded.is_none());
    assert_eq!(s.tool_id(), "selection");
    assert_eq!(s.doc().unwrap().doc.spreads[0].items.len(), items_before);
}

#[test]
fn place_text_honors_explicit_spread_and_coordinates() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 2, "facingPages": false, "margins": 36})).unwrap();
    let selected =
        s.execute("frame.create", &json!({"rect": [50, 50, 200, 150], "content": "text", "text": "Keep"})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [selected]})).unwrap();

    let b64 = crate::cmd::base64_encode(b"Placed at coordinates");
    let res = s.execute("file.place", &json!({"base64": b64, "name": "pos.txt", "spread": 1, "x": 120.0, "y": 240.0})).unwrap();
    let sid = StoryId(res["story"].as_u64().unwrap());
    let d = &s.doc().unwrap().doc;
    // Selected frame on spread 0 is untouched; new frame lands on spread 1 starting at y = 240.
    let kept_story = match &d.item(designcraft_doc::ItemId(selected)).unwrap().content {
        designcraft_doc::Content::Text(tf) => tf.story,
        _ => panic!("expected text frame"),
    };
    assert_eq!(d.story(kept_story).unwrap().text, "Keep");
    assert_eq!(d.spreads[1].items.len(), 1);
    let placed = &d.spreads[1].items[0];
    assert_eq!(placed.bounds().y0, 240.0);
    assert_eq!(d.story(sid).unwrap().text, "Placed at coordinates");

    // Explicit `rect` with a text frame selected also creates a new frame at that rect.
    s.execute("selection.set", &json!({"ids": [selected]})).unwrap();
    let b64_rect = crate::cmd::base64_encode(b"Placed at rect");
    let res = s.execute("file.place", &json!({"base64": b64_rect, "name": "rect.txt", "rect": [220.0, 200.0, 420.0, 320.0]})).unwrap();
    let rect_sid = StoryId(res["story"].as_u64().unwrap());
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.story(kept_story).unwrap().text, "Keep");
    assert_eq!(d.spreads[0].items.len(), 2);
    assert_eq!(d.spreads[0].items[1].bounds(), Rect::new(220.0, 200.0, 420.0, 320.0));
    assert_eq!(d.story(rect_sid).unwrap().text, "Placed at rect");
}

#[test]
fn place_gun_click_on_graphic_frame_keeps_loaded_text_queue_intact() {
    use designcraft_doc::{Content, ItemId};
    use designcraft_tools::{PointerEvent, PointerKind};

    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 1, "margins": 36})).unwrap();
    let v = crate::ViewInfo::at_zoom(1.0);

    let graphic = ItemId(s.execute("frame.create", &json!({"rect": [50, 50, 200, 150], "content": "graphic"})).unwrap()["id"].as_u64().unwrap());
    let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![180; 64] }.to_png();
    s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&png), "name": "photo.png", "frame": graphic.0})).unwrap();
    s.execute("edit.deselectAll", &json!({})).unwrap();

    let files = json!([
        {"base64": crate::cmd::base64_encode(b"First story"), "name": "first.txt"},
        {"base64": crate::cmd::base64_encode(b"Second story"), "name": "second.txt"}
    ]);
    s.execute("place.load", &json!({"files": files})).unwrap();
    assert_eq!(s.tool_id(), "placeGun");

    // Clicking the graphic frame through PlaceGun rejects without creating a frame or advancing the queue.
    let on_graphic = s.layout().to_canvas(SpreadRef::Doc(0), designcraft_geom::Point::new(120.0, 100.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, on_graphic.x, on_graphic.y), v).unwrap();
    let err = s.pointer(&PointerEvent::new(PointerKind::Up, on_graphic.x, on_graphic.y), v).unwrap_err();
    assert!(err.to_string().contains("cannot hold text"), "{err}");
    assert_eq!(s.tool_id(), "placeGun");
    assert_eq!(s.doc().unwrap().doc.spreads[0].items.len(), 1);
    assert!(matches!(s.doc().unwrap().doc.item(graphic).unwrap().content, Content::Graphic(_)));
    assert_eq!(s.loaded.as_ref().and_then(crate::LoadedPlace::as_text).map(|t| t.name.as_str()), Some("first.txt"));
    assert_eq!(s.loaded_queue.len(), 1);

    // Clicking genuinely empty space afterwards places the queued story and advances to the next item.
    let on_empty = s.layout().to_canvas(SpreadRef::Doc(0), designcraft_geom::Point::new(120.0, 300.0));
    s.pointer(&PointerEvent::new(PointerKind::Down, on_empty.x, on_empty.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, on_empty.x, on_empty.y), v).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.spreads[0].items.len(), 2);
    let Content::Text(tf) = &d.spreads[0].items[1].content else { panic!("expected placed text frame") };
    assert_eq!(d.story(tf.story).unwrap().text, "First story");
    assert_eq!(s.loaded.as_ref().and_then(crate::LoadedPlace::as_text).map(|t| t.name.as_str()), Some("second.txt"));
    assert!(s.loaded_queue.is_empty());
}

#[test]
fn autoflow_keeps_odd_and_even_page_starts_on_their_parity_past_pages_too_short() {
    // A start option (or a page break character) puts a huge paragraph on an odd (even) page. That
    // page, a short one, can't hold it, so it moves on: to the next page of that parity, not to
    // whichever frame follows.
    use designcraft_doc::{EVEN_PAGE_BREAK, ODD_PAGE_BREAK};
    let patterns = [("sssswwtttt", true), ("ssstwswttt", true), ("sstsstsstsst", false), ("ssswsstttt", false)];
    for facing in [true, false] {
        for (pat, odd) in patterns {
            for via_break in [false, true] {
                let mut s = Session::new();
                s.execute("file.new", &json!({"pages": 1 + pat.len(), "facingPages": facing})).unwrap();
                let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 80], "content": "text", "text": "x", "caret": true})).unwrap();
                let short: Vec<usize> = pat.char_indices().filter(|&(_, c)| c == 's').map(|(i, _)| i + 2).collect();
                s.execute("layout.pageSize", &json!({"pages": short, "height": 250})).unwrap();
                let mut d = Document::clone(&s.doc().unwrap().doc);
                let sid = StoryId(r["story"].as_u64().unwrap());
                let (start, brk) = match odd {
                    true => (StartParagraph::NextOddPage, ODD_PAGE_BREAK),
                    false => (StartParagraph::NextEvenPage, EVEN_PAGE_BREAK),
                };
                let st = d.story_mut(sid).unwrap();
                if via_break {
                    st.insert(1, &format!("{brk}\nGiant{brk}\nHuge"));
                } else {
                    st.insert(1, "\nGiant\nHuge");
                    st.paras[1].para.start_paragraph = Some(start);
                    st.paras[2].para.start_paragraph = Some(start);
                }
                st.format_chars(1..st.len(), |f| f.over.size = Some(200.0));
                autoflow(&mut d, sid, 50, "test", false).unwrap();
                let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
                let case = format!("{pat} facing {facing} via break {via_break}");
                assert_eq!(cs.overset_at, None, "{case}");
                let st = d.story(sid).unwrap();
                let pages: Vec<(usize, usize)> = st
                    .frames
                    .iter()
                    .filter_map(|f| Some((d.page_of_item(*f)?, cs.frame(*f)?)))
                    .flat_map(|(page, ft)| ft.lines.iter().map(move |l| (l.para, page)))
                    .collect();
                for p in 1..3 {
                    let page = pages.iter().find(|(para, _)| *para == p).map(|(_, page)| *page).expect("the paragraph is set");
                    assert_eq!(d.page_number(page) % 2 == 1, odd, "{case}: paragraph {p} on page {}", page + 1);
                }
            }
        }
    }
}

#[test]
fn a_start_option_on_threaded_frames_of_unequal_pages_keeps_its_parity_through_the_cache() {
    // The pages after the first are already there, threaded, and some are too short for the
    // huge first line the start option puts on them: the paragraph moves on to a page of the same
    // parity, whatever the frames between are, and recomposing after an edit agrees with
    // composing from scratch.
    use designcraft_compose::{Cache, ComposedStory};
    use designcraft_doc::Document;
    let digest = |cs: &ComposedStory| {
        format!(
            "{:?} {:?}",
            cs.overset_at,
            cs.frames.iter().map(|f| (f.frame, f.lines.iter().map(|l| (l.para, l.column)).collect::<Vec<_>>())).collect::<Vec<_>>()
        )
    };
    for facing in [false, true] {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 8, "facingPages": facing})).unwrap();
        s.execute("layout.pageSize", &json!({"pages": [2, 3, 5], "height": 250})).unwrap();
        let d0 = s.doc().unwrap().doc.clone();
        let mut ids = Vec::new();
        for page in 0..8 {
            let (si, pi) = d0.page_loc(page).unwrap();
            let x = d0.spreads[si].pages[pi].x;
            let bottom = if [1, 2, 4].contains(&page) { 200.0 } else { 700.0 };
            let text = if page == 0 { "x" } else { "" };
            let rect = [x + 72.0, 72.0, x + 400.0, bottom];
            ids.push(s.execute("frame.create", &json!({"spread": si, "rect": rect, "content": "text", "text": text})).unwrap());
        }
        for pair in ids.windows(2) {
            s.execute("text.thread", &json!({"from": pair[0]["id"], "to": pair[1]["id"]})).unwrap();
        }
        let sid = StoryId(ids[0]["story"].as_u64().unwrap());
        let mut d = Document::clone(&s.doc().unwrap().doc);
        let st = d.story_mut(sid).unwrap();
        st.insert(1, "\nGiant\nHuge");
        st.format_chars(1..st.len(), |f| f.over.size = Some(200.0));
        let cache = Cache::new();
        for (first, second) in
            [(StartParagraph::NextOddPage, StartParagraph::NextEvenPage), (StartParagraph::NextEvenPage, StartParagraph::NextOddPage)]
        {
            let st = d.story_mut(sid).unwrap();
            st.paras[1].para.start_paragraph = Some(first);
            st.paras[2].para.start_paragraph = Some(second);
            let cached = cache.get(&d, sid, None);
            let fresh = Cache::new().get(&d, sid, None);
            let case = format!("facing {facing} first {first:?}");
            assert_eq!(digest(&cached), digest(&fresh), "{case}: cached composition is stale");
            let lines: Vec<(usize, usize)> = d
                .story(sid)
                .unwrap()
                .frames
                .iter()
                .filter_map(|f| Some((d.page_of_item(*f)?, cached.frame(*f)?)))
                .flat_map(|(page, ft)| ft.lines.iter().map(move |l| (l.para, page)))
                .collect();
            for (para, start) in [(1, first), (2, second)] {
                let page = lines.iter().find(|(p, _)| *p == para).map(|(_, page)| *page).expect("the paragraph is set");
                assert_eq!(d.page_number(page) % 2 == 1, start == StartParagraph::NextOddPage, "{case}: paragraph {para} on page {}", page + 1);
            }
        }
    }
}
