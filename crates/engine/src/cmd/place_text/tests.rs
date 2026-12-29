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

/// File › Place with the caret in a table cell fills that cell instead of a frame, and a table in
/// the file comes in as tabbed text, since a cell can't hold a table.
#[test]
fn placing_with_a_caret_in_a_cell_fills_that_cell() {
    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let styles = format!(r#"<w:styles {W}><w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>"#);
    let tc = |t: &str| format!("<w:tc><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:tc>");
    let row = |a: &str, b: &str| format!("<w:tr>{}{}</w:tr>", tc(a), tc(b));
    let document = format!(
        r#"<w:document {W}><w:body><w:p><w:r><w:t>Lead</w:t></w:r></w:p><w:tbl>{}{}</w:tbl></w:body></w:document>"#,
        row("a", "b"),
        row("c", "d")
    );
    let b64 = super::super::file::base64_encode(&super::word_package(&document, &styles));

    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let sid = StoryId(s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap()["story"].as_u64().unwrap());
    let table = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.setCell", &json!({"row": 0, "col": 0, "text": "Cell"})).unwrap();
    let cell = designcraft_doc::CellAddr { table, row: 0, col: 0 };
    let end = "Cell".len();
    s.doc_mut().unwrap().selection = designcraft_doc::Selection::text(TextSel { story: sid, anchor: end, focus: end, frame: None, cell: Some(cell) });
    let stories = s.doc().unwrap().doc.stories.len();

    let r = s.execute("file.place", &json!({"base64": b64, "name": "a.docx"})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(r["story"].as_u64(), Some(sid.0), "the text went into the cell's story");
    assert_eq!(d.stories.len(), stories, "no new frame or story");
    let text = d.text_story(sid, Some(cell)).unwrap();
    assert!(text.text.starts_with("Cell") && text.len() > end, "the cell's text grows after the caret");
    assert!(text.tables.is_empty() && text.text.contains('\t'), "the file's table comes in as tabbed text");
    assert_eq!(d.story(sid).unwrap().tables.len(), 1, "the target table is still the story's only table");
    d.check().unwrap();
}

/// Text placed into a cell picked with `table.select` leaves the caret after it: the next
/// keystroke goes in there instead of replacing the cell's text as a selected cell would.
#[test]
fn typing_after_placing_into_a_selected_cell_keeps_the_placed_text() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let sid = StoryId(s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap()["story"].as_u64().unwrap());
    let table = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.select", &json!({"story": sid.0, "table": table, "rows": [0, 0], "cols": [0, 0]})).unwrap();
    let b64 = super::super::file::base64_encode(b"Placed");
    s.execute("file.place", &json!({"base64": b64, "name": "a.txt"})).unwrap();
    s.execute("text.insert", &json!({"text": "!"})).unwrap();
    let cell = designcraft_doc::CellAddr { table, row: 0, col: 0 };
    let text = &s.doc().unwrap().doc.text_story(sid, Some(cell)).unwrap().text;
    assert!(text.contains("Placed") && text.contains('!'), "the placed text stays and the typed one joins it: {text:?}");
}

/// Text placed into a cell of an Exactly-height row that it doesn't fit reports overset, as a
/// frame's would: the cell's text is what overflows, not the story around the table.
#[test]
fn placing_more_text_than_an_exact_height_cell_holds_reports_overset() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let sid = StoryId(s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap()["story"].as_u64().unwrap());
    let table = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.setRowHeight", &json!({"story": sid.0, "table": table, "row": 0, "height": 60, "mode": "exactly"})).unwrap();
    let place = |s: &mut Session, text: &str| {
        s.execute("table.select", &json!({"story": sid.0, "table": table, "rows": [0, 0], "cols": [0, 0]})).unwrap();
        let b64 = super::super::file::base64_encode(text.as_bytes());
        s.execute("file.place", &json!({"base64": b64, "name": "a.txt"})).unwrap()["overset"].as_bool()
    };
    assert_eq!(place(&mut s, "Fits"), Some(false), "a short text fits the cell");
    assert_eq!(place(&mut s, &"A line of placed text.\n".repeat(40)), Some(true), "forty lines don't fit 60 pt");
}

/// Update Link of a Formatted on First Import table turned from tall and narrow to short and
/// wide takes the file's shape and texts.
#[test]
fn a_refreshed_table_takes_the_new_shape_when_rows_go_and_columns_come() {
    fn sheet(rows: usize, cols: usize) -> Story {
        let data: Vec<Vec<String>> = (0..rows).map(|r| (0..cols).map(|c| format!("{r}.{c}")).collect()).collect();
        let mut story = Story::with_text(StoryId(1), "", ParaFormat::default());
        story.insert_table(0, designcraft_doc::Table::from_strings(1, &data, 200.0, &ParaFormat::default(), &Default::default()));
        story
    }
    let (mut story, from) = (sheet(6, 2), sheet(2, 5));
    let (_, replaced) = super::refresh::refresh(&designcraft_doc::Styles::default(), &mut story, 1, &from).unwrap();
    let (t, f) = (&story.tables[&1], &from.tables[&1]);
    assert_eq!((t.nrows(), t.ncols()), (f.nrows(), f.ncols()), "the file's shape");
    let last = |t: &designcraft_doc::Table| t.cell(t.nrows() - 1, t.ncols() - 1).unwrap().text.text.clone();
    assert_eq!(last(t), last(f), "the far corner holds the file's text");
    assert!(replaced, "rows went");
    story.check().unwrap();
}

/// A placed `.docx` table takes what the file leaves unset from the cell style [Basic Table] gives
/// it, on placing and again on Update Link.
#[test]
fn a_placed_docx_table_takes_the_basic_table_cell_style() {
    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let styles = format!(r#"<w:styles {W}><w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>"#);
    let docx = |t: &str| {
        let cell = format!("<w:tc><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:tc>");
        let document = format!(r#"<w:document {W}><w:body><w:tbl><w:tr>{cell}{cell}</w:tr></w:tbl></w:body></w:document>"#);
        super::word_package(&document, &styles)
    };
    let path = std::env::temp_dir().join(format!("dc-place-table-style-{}.docx", std::process::id()));
    std::fs::write(&path, docx("a")).unwrap();

    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]", "insets": 8})).unwrap();
    s.execute("style.table.edit", &json!({"name": "[Basic Table]", "body": "Body"})).unwrap();
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "link": true})).unwrap();
    let sid = StoryId(r["story"].as_u64().unwrap());
    let check = |s: &Session, text: &str| {
        let story = s.doc().unwrap().doc.story(sid).unwrap();
        let t = story.tables.values().next().unwrap();
        assert_eq!(t.cells.len(), 2);
        for c in &t.cells {
            assert_eq!((c.text.text.as_str(), c.style.as_str(), c.fill.as_str(), c.insets), (text, "Body", "[Black]", [8.0; 4]));
        }
    };
    check(&s, "a");

    std::fs::write(&path, docx("changed")).unwrap();
    assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 1);
    check(&s, "changed");
    let _ = std::fs::remove_file(&path);
}

/// Placing text with autoflow into a document whose primary text frame is empty flows into
/// that frame instead of making a new one over it (gap 26).
#[test]
fn autoflow_flows_into_an_empty_primary_frame() {
    let dir = std::env::temp_dir().join(format!("dc-place-primary-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.txt");
    std::fs::write(&path, "Words keep coming and the page fills up quickly with them. ".repeat(250)).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 3, "facingPages": false, "primaryTextFrame": true})).unwrap();
    let (p, frames, pages) = {
        let d = &s.doc().unwrap().doc;
        let p = d.settings.primary_story.expect("primary story");
        let frames = d.story(p).unwrap().frames.clone();
        let pages: Vec<_> = (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect();
        assert_eq!(frames.len(), pages.len());
        (p, frames, pages)
    };
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "page": 1, "autoflow": true})).unwrap();
    assert_eq!(r["overset"], false, "{r}");
    assert_eq!(r["pagesAdded"], 0, "{r}");
    assert_eq!(r["story"].as_u64(), Some(p.0), "{r}");
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.settings.primary_story, Some(p));
    assert_eq!(d.story(p).unwrap().frames, frames);
    assert_eq!((0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>(), pages);
    assert_eq!(d.spreads.iter().map(|sp| sp.items.len()).sum::<usize>(), frames.len());
    for (i, f) in frames.iter().enumerate() {
        let page = d.page_of_item(*f).expect("frame on its page");
        assert_eq!(page, i, "frame {i}");
        assert_eq!(d.item(*f).unwrap().bounds(), d.page(page).unwrap().margin_rect(), "frame {i}");
        let tf = d.item(*f).unwrap().text_frame().unwrap();
        let cols = &d.page(page).unwrap().columns;
        assert_eq!((tf.options.columns, tf.options.gutter), (cols.count.max(1), cols.gutter), "frame {i}");
    }
    let cs = designcraft_compose::compose_story(d, p, &Default::default());
    assert!(cs.overset_at.is_none(), "{r}");
    assert!(frames.iter().filter(|f| cs.frame(**f).is_some_and(|ft| !ft.range.is_empty())).count() > 1);
    d.check().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Autoflow on a page whose following pages have empty primary frames threads through those
/// frames instead of adding new ones over them.
#[test]
fn autoflow_flows_into_following_primary_frames() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 3, "facingPages": false, "primaryTextFrame": true})).unwrap();
    let frames = {
        let d = &s.doc().unwrap().doc;
        let p = d.settings.primary_story.expect("primary story");
        let frames = d.story(p).unwrap().frames.clone();
        assert_eq!(frames.len(), 3);
        frames
    };
    // The primary frames on the following pages stay as they are; no page is pruned meanwhile.
    s.execute("prefs.set", &json!({"smartTextReflow": false})).unwrap();
    s.execute("edit.clear", &json!({"ids": [frames[0].0]})).unwrap();
    let m = s.doc().unwrap().doc.page(0).unwrap().margin_rect();
    let text = "Words keep coming and the page fills up quickly with them. ".repeat(40);
    let id = s
        .execute("frame.create", &json!({"spread": 0, "rect": [m.x0, m.y0, m.x0 + 150.0, m.y0 + 100.0], "content": "text", "text": text}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let r = s
        .execute("text.thread", &json!({"from": id, "rect": [m.x0, m.y0 + 120.0, m.x0 + 150.0, m.y0 + 300.0], "spread": 0, "autoflow": true}))
        .unwrap();
    assert_eq!(r["overset"], false, "{r}");
    assert_eq!(r["pagesAdded"], 0, "{r}");
    let d = &s.doc().unwrap().doc;
    let sid = StoryId(r["story"].as_u64().unwrap());
    let story = d.story(sid).unwrap();
    assert_eq!(d.settings.primary_story, Some(sid));
    assert!(frames[1..].iter().all(|f| story.frames.contains(f)), "{:?}", story.frames);
    for (i, f) in frames.iter().enumerate().skip(1) {
        assert_eq!(d.page_of_item(*f), Some(i), "primary frame {i}");
        let on_page: Vec<_> = d.spreads.iter().flat_map(|sp| sp.items.iter()).filter(|it| d.page_of_item(it.id) == Some(i)).map(|it| it.id).collect();
        assert_eq!(on_page, vec![*f], "page {i} holds only its primary frame");
    }
    d.check().unwrap();
}

/// Autoflow adds a primary-shaped frame on a following page that has no primary frame: one on
/// the live area with the page's columns, like the primary frames Smart Text Reflow adds.
#[test]
fn autoflow_flows_into_a_following_page_frame_with_the_page_columns() {
    let dir = std::env::temp_dir().join(format!("dc-place-primary-cols-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.txt");
    std::fs::write(&path, "Words keep coming and the page fills up quickly with them. ".repeat(120)).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 2, "facingPages": false, "columns": 2, "gutter": 18, "primaryTextFrame": true}))
        .unwrap();
    let frames = {
        let d = &s.doc().unwrap().doc;
        let p = d.settings.primary_story.expect("primary story");
        let frames = d.story(p).unwrap().frames.clone();
        assert_eq!(frames.len(), 2);
        frames
    };
    // The second page has no primary frame; disable pruning while it is cleared.
    s.execute("prefs.set", &json!({"smartTextReflow": false})).unwrap();
    s.execute("edit.clear", &json!({"ids": [frames[1].0]})).unwrap();
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "page": 1, "autoflow": true})).unwrap();
    assert_eq!(r["overset"], false, "{r}");
    assert_eq!(r["pagesAdded"], 0, "{r}");
    let d = &s.doc().unwrap().doc;
    let sid = StoryId(r["story"].as_u64().unwrap());
    assert_eq!(d.settings.primary_story, Some(sid));
    let story = d.story(sid).unwrap();
    assert_eq!(story.frames.len(), 2, "{:?}", story.frames);
    assert!(story.frames.contains(&frames[0]));
    let added = story.frames[1];
    assert_ne!(added, frames[0]);
    assert_eq!(d.page_of_item(added), Some(1));
    let it = d.item(added).unwrap();
    assert_eq!(it.bounds(), d.page(1).unwrap().margin_rect());
    let tf = it.text_frame().unwrap();
    let cols = &d.page(1).unwrap().columns;
    assert_eq!((tf.options.columns, tf.options.gutter), (cols.count.max(1), cols.gutter));
    assert_eq!((tf.options.columns, tf.options.gutter), (2, 18.0));
    assert_eq!(d.spreads.iter().map(|sp| sp.items.len()).sum::<usize>(), 2);
    let cs = designcraft_compose::compose_story(d, sid, &Default::default());
    assert!(cs.overset_at.is_none(), "{r}");
    assert!(story.frames.iter().all(|f| cs.frame(*f).is_some_and(|ft| !ft.range.is_empty())));
    d.check().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Placing with autoflow on page 2 of a primary text frame document starts a new tail story
/// there; the frames before it keep an empty story on page 1.
#[test]
fn autoflow_flows_into_a_mid_chain_primary_frame_and_splits_the_story() {
    let dir = std::env::temp_dir().join(format!("dc-place-primary-split-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.txt");
    std::fs::write(&path, "Words keep coming and the page fills up quickly with them. ".repeat(150)).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"preset": "Letter", "pages": 3, "facingPages": false, "primaryTextFrame": true})).unwrap();
    let (p, frames) = {
        let d = &s.doc().unwrap().doc;
        let p = d.settings.primary_story.expect("primary story");
        let frames = d.story(p).unwrap().frames.clone();
        assert_eq!(frames.len(), 3);
        (p, frames)
    };
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "page": 2, "autoflow": true})).unwrap();
    assert_eq!(r["overset"], false, "{r}");
    assert_eq!(r["pagesAdded"], 0, "{r}");
    let placed = StoryId(r["story"].as_u64().unwrap());
    assert_ne!(placed, p, "{r}");
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.settings.primary_story, Some(placed));
    assert_eq!(d.story(placed).unwrap().frames.as_slice(), &frames[1..]);
    assert_eq!(d.story(p).unwrap().frames, vec![frames[0]]);
    assert!(d.story(p).unwrap().text.is_empty());
    assert_eq!(d.page_of_item(frames[0]), Some(0));
    let old = designcraft_compose::compose_story(d, p, &Default::default());
    assert!(old.frame(frames[0]).is_none_or(|ft| ft.range.is_empty()));
    assert_eq!(d.spreads.iter().map(|sp| sp.items.len()).sum::<usize>(), 3);
    let cs = designcraft_compose::compose_story(d, placed, &Default::default());
    assert!(cs.overset_at.is_none(), "{r}");
    d.check().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
