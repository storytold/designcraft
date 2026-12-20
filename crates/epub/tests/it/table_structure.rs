use designcraft_doc::build::NewDocument;
use designcraft_doc::geom::Rect;
use designcraft_doc::{CaptionPosition, Document, ParaFormat, SpreadRef, Story, StoryId, Table, TextDirection};
use designcraft_epub::story_html;

#[test]
fn header_columns_and_captions_export_as_table_structure() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 300.0, 400.0), lid, "Table 1\nAfter", ParaFormat::default()).unwrap();
    let mut t = Table::new(1, 2, 2, 0, 0, 200.0);
    for (r, c, s) in [(0, 0, "Rome"), (0, 1, "Lazio"), (1, 0, "Turin"), (1, 1, "Piedmont")] {
        t.cell_mut(r, c).unwrap().text = Story::with_text(StoryId(0), s, ParaFormat::default());
    }
    t.options.header_cols = 1;
    t.options.caption_position = CaptionPosition::Before;
    let st = d.story_mut(sid).unwrap();
    st.insert_table("Table 1\n".len(), t);
    let caption = st.paras.iter().position(|p| p.table.is_some()).unwrap() - 1;
    st.paras[caption].caption_of = Some(1);

    let html = story_html(&d, sid);
    let (open, close) = (html.find("<table>").unwrap(), html.find("</table>").unwrap());
    let inside = &html[open..close];
    for city in ["Rome", "Turin"] {
        let cell = inside.find(city).unwrap_or_else(|| panic!("{city} in the table:\n{html}"));
        assert!(inside[..cell].rfind("<th scope=\"row\">") > inside[..cell].rfind("</t"), "{city} is a row header:\n{html}");
    }
    let region = inside.find("Lazio").unwrap();
    assert!(inside[..region].rfind("<td>") > inside[..region].rfind("<th"), "a body column stays a data cell:\n{html}");
    let at = html.find("Table 1").unwrap();
    assert!(open < at && at < close, "the caption is inside the table:\n{html}");
    let caption_open = inside.find("<caption>").unwrap_or_else(|| panic!("no <caption> element in the table:\n{html}"));
    assert!(Some(caption_open) < inside.find("Table 1"), "inside its caption element:\n{html}");
    assert_eq!(html.matches("Table 1").count(), 1, "and not also at its story place:\n{html}");
    assert!(html.find("After") > Some(close), "the paragraph after the table stays where it is:\n{html}");
}

/// A story whose table runs right to left, its first cell holding "Rome" and, if given, a nested table.
fn right_to_left_table(nested: Option<Table>) -> (Document, StoryId) {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 300.0, 400.0), lid, "Before\n", ParaFormat::default()).unwrap();
    let mut t = Table::new(1, 1, 2, 0, 0, 200.0);
    t.options.direction = TextDirection::RightToLeft;
    let mut text = Story::with_text(StoryId(0), "Rome", ParaFormat::default());
    if let Some(inner) = nested {
        let end = text.len();
        text.insert_table(end, inner);
    }
    t.cell_mut(0, 0).unwrap().text = text;
    let st = d.story_mut(sid).unwrap();
    let end = st.len();
    st.insert_table(end, t);
    (d, sid)
}

#[test]
fn a_left_to_right_table_nested_in_a_right_to_left_one_says_so() {
    let mut inner = Table::new(2, 1, 2, 0, 0, 100.0);
    inner.cell_mut(0, 0).unwrap().text = Story::with_text(StoryId(0), "Inner", ParaFormat::default());
    let (d, sid) = right_to_left_table(Some(inner));
    let html = story_html(&d, sid);
    let opens: Vec<&str> = html.match_indices("<table").map(|(i, _)| &html[i..i + html[i..].find('>').unwrap()]).collect();
    let [outer, inner] = opens[..] else { panic!("two tables:\n{html}") };
    assert!(outer.contains("dir=\"rtl\""), "{html}");
    assert!(inner.contains("dir=\"ltr\""), "the nested table doesn't take its parent's direction:\n{html}");
}

#[test]
fn left_to_right_paragraphs_in_a_right_to_left_table_say_so() {
    let (d, sid) = right_to_left_table(None);
    let html = story_html(&d, sid);
    let cell = html.find("Rome").unwrap_or_else(|| panic!("the cell text:\n{html}"));
    let open = html[..cell].rfind("<p").unwrap_or_else(|| panic!("a paragraph holds the cell text:\n{html}"));
    assert!(html[open..cell].contains("dir=\"ltr\""), "the table's direction doesn't change its paragraphs':\n{html}");
}
