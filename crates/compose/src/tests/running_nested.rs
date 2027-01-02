//! Running headers that read a story whose own table cells or notes show a running header too
//! (#3526).

use designcraft_doc::vars::{Use, VarKind, var_char};
use designcraft_doc::{CrossRef, Table};

use super::*;

const HEADING: &str = "Heading";

/// Where a story keeps its own running header, outside its top-level text.
#[derive(Clone, Copy, Debug)]
enum Nest {
    Cell,
    NestedTable,
    Footnote,
    FootnoteInCell,
    Endnote,
}

/// Put `var` into `story`, in its last paragraph, as `nest` says.
fn nest_variable(story: &mut Story, var: &str, nest: Nest) {
    let end = story.len();
    let one_cell = |id: u64, fill: &dyn Fn(&mut Story)| {
        let mut t = Table::new(id, 1, 1, 0, 0, 200.0);
        fill(&mut t.cells[0].text);
        t
    };
    match nest {
        Nest::Cell => {
            story.insert_table(end, one_cell(77, &|c| c.insert(0, var)));
        }
        Nest::NestedTable => {
            let outer = one_cell(77, &|c| {
                c.insert_table(0, one_cell(78, &|c| c.insert(0, var)));
            });
            story.insert_table(end, outer);
        }
        Nest::Footnote => {
            story.insert_note(end, var, ParaFormat::default()).unwrap();
        }
        Nest::FootnoteInCell => {
            let cell = one_cell(77, &|c| {
                c.insert(0, "ref");
                c.insert_note(3, var, ParaFormat::default()).unwrap();
            });
            story.insert_table(end, cell);
        }
        Nest::Endnote => {
            story.insert_endnote(end, var, ParaFormat::default()).unwrap();
        }
    }
}

/// Set the paragraphs of `story` whose text is one of `words` in the Heading style.
fn set_headings(story: &mut Story, words: &[&str]) {
    for (i, r) in story.para_ranges().into_iter().enumerate() {
        if words.contains(&story.text[r].trim_end()) {
            story.paras[i].style = HEADING.into();
        }
    }
}

/// A document of `pages` pages whose Running Header variable reads the Heading style, and that
/// variable's character.
fn running_doc(pages: usize) -> (Document, String) {
    let _ = FontDb::global().families();
    let mut d = Document::new(&NewDocument { pages, facing_pages: false, ..Default::default() });
    let i = d.variable("Running Header").unwrap();
    d.text_variables[i].kind = VarKind::RunningHeader { style: HEADING.into(), use_: Use::FirstOnPage, character: false };
    (d, var_char(i).unwrap().to_string())
}

/// A story in frames on pages 1 and 2, with heading "Alpha" on page 1 and "Beta" on page 2.
fn two_page_story(d: &mut Document) -> StoryId {
    let lid = d.default_layer();
    let r = Rect::new(36.0, 100.0, 400.0, 500.0);
    let text = format!("Alpha\nbody{}\nBeta\nbody", designcraft_doc::story::FRAME_BREAK);
    let (a, sid) = d.add_text_frame(SpreadRef::Doc(0), r, lid, &text, ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(1), r, lid, "", ParaFormat::default()).unwrap();
    d.thread(a, b).unwrap();
    set_headings(d.story_mut(sid).unwrap(), &["Alpha", "Beta"]);
    sid
}

/// The visible text of every table cell and footnote of `cs`, at any depth.
fn nested_text(cs: &ComposedStory) -> String {
    let mut out = String::new();
    let mut todo = vec![cs];
    while let Some(cs) = todo.pop() {
        for f in &cs.frames {
            let inner = f.tables.iter().flat_map(|t| &t.cells).map(|c| &c.text).chain(f.notes.iter().map(|n| &n.text));
            for c in inner {
                out.extend(line_texts(c));
                todo.push(c);
            }
        }
    }
    out
}

/// A parent page's running header shows a story's headings on each page, wherever that story
/// holds a running header of its own, and that one shows the heading of its own page.
#[test]
fn headings_are_indexed_when_their_story_nests_a_running_header() {
    for nest in [Nest::Cell, Nest::NestedTable, Nest::Footnote, Nest::FootnoteInCell, Nest::Endnote] {
        let (mut d, var) = running_doc(2);
        let main = two_page_story(&mut d);
        nest_variable(d.story_mut(main).unwrap(), &var, nest);
        let lid = d.default_layer();
        let (_, header) = d.add_text_frame(SpreadRef::Parent(0), Rect::new(36.0, 20.0, 400.0, 60.0), lid, &var, ParaFormat::default()).unwrap();
        d.check().unwrap();
        assert!(crate::vars::has_running(&d, d.story(main).unwrap()), "{nest:?}");

        // Each story first on a cold cache: either one can start the index build.
        for main_first in [false, true] {
            let cache = Cache::new();
            if main_first {
                cache.get(&d, main, None);
            }
            let header_on = |page| line_texts(&cache.get(&d, header, Some(page))).concat();
            assert_eq!((header_on(0), header_on(1)), ("Alpha".into(), "Beta".into()), "{nest:?}, main first: {main_first}");
            // An endnote's text shows in the endnote frame's story, not in this one.
            if !matches!(nest, Nest::Endnote) {
                let own = nested_text(&cache.get(&d, main, None));
                assert!(own.contains("Beta") && !own.contains("Alpha"), "{nest:?}, main first: {main_first}: {own:?}");
            }
        }
    }
}

/// Two stories that each hold headings and a running header in a cell don't wait for each other's
/// index: both are indexed, and both cells show the page's first heading.
#[test]
fn stories_that_nest_running_headers_index_each_other() {
    let (mut d, var) = running_doc(1);
    let lid = d.default_layer();
    let sids = [("Alpha", 36.0), ("Beta", 300.0)].map(|(head, y)| {
        let (_, sid) =
            d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, y, 400.0, y + 200.0), lid, &format!("{head}\nbody"), ParaFormat::default()).unwrap();
        let st = d.story_mut(sid).unwrap();
        set_headings(st, &[head]);
        nest_variable(st, &var, Nest::Cell);
        sid
    });
    let cache = Cache::new();
    for sid in sids {
        assert_eq!(nested_text(&cache.get(&d, sid, None)), "Alpha");
    }
    assert_eq!(cache.running_index(&d).value(HEADING, false, Use::LastOnPage, 0), "Beta");
}

/// Building the cross-reference index first leaves no running-header index made from unresolved
/// cross-references: a heading that resolved references push to page 2 is found there, though
/// another heading source nests a running header.
#[test]
fn the_cross_reference_index_does_not_leave_an_unfinished_running_index() {
    let (mut d, var) = running_doc(2);
    // A long page name, so the resolved references take far more room than unresolved ones.
    let section = d.sections.first_mut().unwrap();
    section.prefix = "Appendix of Synthetic Tables ".into();
    section.include_prefix = true;
    let lid = d.default_layer();
    // The reference's destination, in a story that holds a heading and nests a running header.
    let (_, target) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 400.0, 200.0), lid, "Alpha\nbody", ParaFormat::default()).unwrap();
    let st = d.story_mut(target).unwrap();
    set_headings(st, &["Alpha"]);
    let anchor = st.insert_anchor(st.len(), "Target");
    nest_variable(st, &var, Nest::Cell);
    // The references, then a heading.
    let r = Rect::new(36.0, 220.0, 400.0, 400.0);
    let (a, refs) = d.add_text_frame(SpreadRef::Doc(0), r, lid, "See \nBeta", ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(1), r, lid, "", ParaFormat::default()).unwrap();
    d.thread(a, b).unwrap();
    let st = d.story_mut(refs).unwrap();
    set_headings(st, &["Beta"]);
    st.insert_xref(4, CrossRef { target: anchor, text: Some("<pageNum /> ".repeat(30)), ..Default::default() });
    d.check().unwrap();

    let last_on = |cache: &Cache, page| cache.running_index(&d).value(HEADING, false, Use::LastOnPage, page);
    let cache = Cache::new();
    assert_eq!(cache.xref_index(&d).page_index(anchor), Some(0));
    assert_eq!((last_on(&cache, 0), last_on(&cache, 1)), ("Alpha".into(), "Beta".into()));
    let cold = Cache::new();
    assert_eq!((last_on(&cold, 0), last_on(&cold, 1)), ("Alpha".into(), "Beta".into()));
}
