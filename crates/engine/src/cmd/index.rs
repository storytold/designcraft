//! Index: page references (New Page Reference) and Generate Index.

use designcraft_compose::Cache;
use designcraft_doc::index::{IndexRange, IndexRef, IndexSpec, Resolved};
use designcraft_doc::{Document, INDEX_MARK, ParaAttrs, ParaFormat, ParagraphStyle, SpreadRef, StoryId, TextSel};
use designcraft_geom::Rect;
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "index.addReference",
            "New Page Reference…",
            ["Layout", "Index"],
            None,
            "{topic?: \"Level 1 > Level 2\" (default: the selected text), topics?: [level 1..4] (takes precedence over topic when supplied as an array), sort?: \"key 1 > key 2\" or [keys] (sort each level as this instead of its text), range?: currentPage|toEndOfStory|suppressPageRange|nextParagraphs|see|seeAlso, paragraphs?: n, target?: topic for see/seeAlso} — a marker at the insertion point",
            in_story_text,
            add_reference
        ),
        cmd!(query "index.list", "Index Page References", [], None, "{} → [{story, pos, topics, sort, range, page}]", has_doc, list),
        cmd!(
            "index.generate",
            "Generate Index…",
            ["Layout", "Index"],
            None,
            "{title?: \"Index\", sectionHeadings?: true, runIn?: false, page?: 1-based page for a new frame, rect?: [x0,y0,x1,y1]} — replaces the existing index; overset text flows into empty pages, adding pages as needed → {story, entries, pagesAdded, overset}",
            has_doc,
            generate
        ),
        cmd!("index.update", "Update Index", ["Layout", "Index"], None, "{} — regenerate the existing index", has_index, |s, _| {
            let spec = s.doc()?.doc.index.clone().ok_or_else(|| bad("index.update", "no index"))?;
            fill_index(s, spec, None)
        }),
    ]
}

fn in_story_text(s: &Session) -> std::result::Result<(), String> {
    super::has_text(s)?;
    match s.active().and_then(|d| d.selection.text) {
        Some(t) if t.cell.is_some() => Err("index markers go in story text".into()),
        _ => Ok(()),
    }
}

fn has_index(s: &Session) -> std::result::Result<(), String> {
    match s.doc() {
        Ok(st) if st.doc.index.as_ref().is_some_and(|t| st.doc.story(t.story).is_some()) => Ok(()),
        _ => Err("the document has no index".into()),
    }
}

fn add_reference(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc()?;
    let t = st.selection.text.ok_or_else(|| bad("index.addReference", "no insertion point"))?;
    let selected = st.doc.story(t.story).map(|x| designcraft_doc::xref::clean(x.slice(t.range()))).unwrap_or_default();
    // Levels as written, blank ones included, so a sort key stays with the level it was typed for.
    let levels: Vec<String> = if let Some(a) = p.get("topics").and_then(Value::as_array) {
        a.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).collect()
    } else if let Some(t) = str_param(p, "topic") {
        t.split('>').map(|s| s.trim().to_string()).collect()
    } else if !selected.is_empty() {
        vec![selected]
    } else {
        return Err(bad("index.addReference", "give `topic` or select the text to index"));
    };
    let (topics, sort) = keep_filled_levels(levels, &sort_levels(p.get("sort")));
    if topics.is_empty() || topics.len() > 4 {
        return Err(bad("index.addReference", "1 to 4 topic levels"));
    }
    let target = || str_param(p, "target").unwrap_or("").to_string();
    let range = match str_param(p, "range").unwrap_or("currentPage") {
        "currentPage" => IndexRange::CurrentPage,
        "toEndOfStory" => IndexRange::ToEndOfStory,
        "suppressPageRange" => IndexRange::SuppressPageRange,
        "nextParagraphs" => {
            IndexRange::NextParagraphs(p.get("paragraphs").and_then(Value::as_u64).map_or(1, |x| u32::try_from(x).unwrap_or(u32::MAX)))
        }
        "see" => IndexRange::See(target()),
        "seeAlso" => IndexRange::SeeAlso(target()),
        r => return Err(bad("index.addReference", format!("unknown range `{r}`"))),
    };
    let r = IndexRef { topics, sort, range };
    s.edit(|d, sel| {
        let st = d.story_mut(t.story).ok_or(designcraft_doc::DocError::NoStory(t.story))?;
        // InDesign puts the marker before the selected text.
        let at = t.range().start.min(st.len());
        st.insert_index_ref(at, r.clone());
        let shift = INDEX_MARK.len_utf8();
        if t.cell.is_none() {
            d.adjust_text_ranges(t.story, at..at, shift);
        }
        sel.text = Some(TextSel { anchor: t.anchor + shift, focus: t.focus + shift, ..t });
        Ok(json!({"pos": at}))
    })
}

/// The sort-as keys of `sort`, one per topic level: a list, or one string with the levels split by `>`
/// as the topic is (the form's text field gives a string).
fn sort_levels(sort: Option<&Value>) -> Vec<String> {
    let key = |v: &Value| match v {
        Value::String(s) => s.trim().to_string(),
        // The form turns typed `1984` or `true` into a number or boolean; the key is the text typed.
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    };
    match sort {
        Some(Value::Array(a)) => a.iter().map(key).collect(),
        Some(Value::String(s)) => s.split('>').map(|k| k.trim().to_string()).collect(),
        Some(v @ (Value::Number(_) | Value::Bool(_))) => vec![key(v)],
        _ => Vec::new(),
    }
}

/// The non-blank topic levels with their sort keys (a blank key sorts by the topic).
fn keep_filled_levels(levels: Vec<String>, sort: &[String]) -> (Vec<String>, Vec<String>) {
    let kept: Vec<(String, String)> =
        levels.into_iter().enumerate().filter(|(_, t)| !t.is_empty()).map(|(i, t)| (t, sort.get(i).cloned().unwrap_or_default())).collect();
    let sort = if kept.iter().all(|(_, k)| k.is_empty()) { Vec::new() } else { kept.iter().map(|(_, k)| k.clone()).collect() };
    (kept.into_iter().map(|(t, _)| t).collect(), sort)
}

/// Every page reference with its page span.
fn resolve(cache: &Cache, d: &Document, skip: Option<StoryId>) -> Vec<(StoryId, usize, Resolved)> {
    let mut out = Vec::new();
    for st in d.stories.values().filter(|st| !st.index_refs.is_empty() && Some(st.id) != skip) {
        let cs = cache.get(d, st.id, None);
        let page = |pos: usize| designcraft_compose::vars::page_of(d, &cs, pos);
        for ((pos, _), r) in st.text.match_indices(INDEX_MARK).zip(&st.index_refs) {
            let start = page(pos);
            let end = match &r.range {
                IndexRange::ToEndOfStory => page(st.len().saturating_sub(1)),
                IndexRange::NextParagraphs(n) => {
                    let ranges = st.para_ranges();
                    let n = usize::try_from(*n).unwrap_or(usize::MAX);
                    let pi = st.para_at(pos).saturating_add(n).min(ranges.len().saturating_sub(1));
                    ranges.get(pi).and_then(|r| page(r.end.saturating_sub(1).max(r.start)))
                }
                _ => start,
            };
            let pages = match (start, end) {
                (Some(a), Some(b)) => Some((a, b.max(a))),
                (Some(a), None) => Some((a, a)),
                _ => None,
            };
            out.push((st.id, pos, Resolved { r: (**r).clone(), pages }));
        }
    }
    out
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let d = s.doc()?.doc.clone();
    let rs = resolve(&s.cache, &d, None);
    Ok(Value::Array(
        rs.into_iter()
            .map(|(sid, pos, r)| json!({"story": sid.0, "pos": pos, "topics": r.r.topics, "sort": r.r.sort, "range": r.r.range, "page": r.pages.map(|p| d.page_name(p.0))}))
            .collect(),
    ))
}

fn ensure_styles(d: &mut Document) {
    let mut want = vec![
        ("Index Title", ParaAttrs { space_after: Some(12.0), ..Default::default() }, Some(16.0)),
        (
            "Index Section Head",
            ParaAttrs { space_before: Some(8.0), space_after: Some(2.0), keep_with_next: Some(2), ..Default::default() },
            Some(11.0),
        ),
    ];
    let levels = [("Index Level 1", 0.0), ("Index Level 2", 12.0), ("Index Level 3", 24.0), ("Index Level 4", 36.0)];
    for (name, indent) in levels {
        // Hanging indent so turnover lines stand out from subtopics.
        want.push((name, ParaAttrs { left_indent: Some(indent + 12.0), first_line_indent: Some(-12.0), ..Default::default() }, None));
    }
    let missing: Vec<_> = want.into_iter().filter(|(n, ..)| d.styles.para(n).is_none()).collect();
    if missing.is_empty() {
        return;
    }
    let st = d.styles_mut();
    for (name, para, size) in missing {
        st.paragraph.push(ParagraphStyle {
            name: name.into(),
            based_on: Some(designcraft_doc::story::BASIC_PARAGRAPH.into()),
            next_style: None,
            para,
            chars: designcraft_doc::CharAttrs { size, ..Default::default() },
            shortcut: String::new(),
        });
    }
}

fn fill_index(s: &mut Session, spec: IndexSpec, new_frame: Option<(usize, Option<Rect>)>) -> Result<Value> {
    let d0 = s.doc()?.doc.clone();
    let existing = d0.index.as_ref().map(|i| i.story).filter(|sid| d0.story(*sid).is_some());
    let cache = s.cache.clone();
    s.edit(|d, sel| {
        ensure_styles(d);
        let story = match existing {
            Some(sid) => sid,
            None => {
                let (page, rect) = new_frame.unwrap_or((0, None));
                let (si, pi) = d.page_loc(page).ok_or_else(|| bad("index.generate", format!("no page {}", page + 1)))?;
                let r: Rect = rect.unwrap_or_else(|| d.spreads[si].pages[pi].margin_rect());
                let layer = d.default_layer();
                let (fid, sid) = d.add_text_frame(SpreadRef::Doc(si), r, layer, "", ParaFormat::default())?;
                *sel = designcraft_doc::Selection::items(vec![fid]);
                sid
            }
        };
        d.index = Some(IndexSpec { story, ..spec.clone() });
        let cmd = if existing.is_some() { "index.update" } else { "index.generate" };
        let (entries, pages) = super::fill_and_flow(d, story, cmd, |d| write_index(&cache, d, &spec, story))?;
        let overset = designcraft_compose::compose_story(d, story, &Default::default()).overset_at.is_some();
        Ok(json!({"story": story.0, "entries": entries, "pagesAdded": pages, "overset": overset}))
    })
}

/// Replace the index story's text with the entries on their current pages; returns how many.
fn write_index(cache: &Cache, d: &mut Document, spec: &IndexSpec, story: StoryId) -> Result<usize> {
    let resolved: Vec<Resolved> = resolve(cache, d, Some(story)).into_iter().map(|(_, _, r)| r).collect();
    let paras = designcraft_doc::index::build(spec, &resolved, &|p| d.page_name(p));
    let text = paras.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n");
    let st = d.story_mut(story).ok_or(designcraft_doc::DocError::NoStory(story))?;
    let len = st.len();
    st.replace(0..len, &text);
    for (pi, r) in st.para_ranges().into_iter().enumerate() {
        if let Some((name, _)) = paras.get(pi) {
            st.format_paras(r.start..r.start, |f| *f = ParaFormat { style: name.clone(), ..Default::default() });
        }
    }
    d.prune_story_text_ranges(story);
    Ok(paras.iter().filter(|(s, _)| s.starts_with("Index Level")).count())
}

fn generate(s: &mut Session, p: &Value) -> Result<Value> {
    let mut spec = s.doc()?.doc.index.clone().unwrap_or_default();
    if let Some(t) = str_param(p, "title") {
        spec.title = t.into();
    }
    if let Some(b) = p.get("sectionHeadings").and_then(Value::as_bool) {
        spec.section_headings = b;
    }
    if let Some(b) = p.get("runIn").and_then(Value::as_bool) {
        spec.run_in = b;
    }
    let page = p.get("page").and_then(Value::as_u64).unwrap_or(1).max(1) as usize - 1;
    fill_index(s, spec, Some((page, super::rect_param(p, "rect"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_references_build_an_index() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
        let mut sids = vec![];
        for page in 0..3usize {
            let sp = s.doc().unwrap().doc.page_loc(page).unwrap().0;
            let text = ["Kerning adjusts pairs.", "Leading sets line spacing. Kerning again.", "Grids organise pages."][page];
            let r = s.execute("frame.create", &json!({"spread": sp, "rect": [72, 72, 400, 300], "content": "text", "text": text})).unwrap();
            sids.push(s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story);
        }
        // Topic from the selected word, explicit nested topics, a See reference.
        s.execute("text.select", &json!({"story": sids[0].0, "anchor": 0, "focus": 7})).unwrap();
        s.execute("index.addReference", &json!({})).unwrap();
        s.execute("text.select", &json!({"story": sids[1].0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("index.addReference", &json!({"topic": "Type > Leading"})).unwrap();
        s.execute("text.select", &json!({"story": sids[1].0, "anchor": 30, "focus": 30})).unwrap();
        s.execute("index.addReference", &json!({"topic": "Kerning"})).unwrap();
        s.execute("text.select", &json!({"story": sids[2].0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("index.addReference", &json!({"topic": "Line spacing", "range": "see", "target": "Type: Leading"})).unwrap();
        // The marker doesn't change the selection's text.
        let st = s.doc().unwrap().doc.story(sids[0]).unwrap().clone();
        let sel = s.doc().unwrap().selection.text.unwrap();
        let _ = sel;
        assert!(st.text.starts_with(INDEX_MARK));
        let l = s.execute("index.list", &json!({})).unwrap();
        assert_eq!(l.as_array().unwrap().len(), 4);
        s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
        let r = s.execute("index.generate", &json!({"page": 4})).unwrap();
        let sid = StoryId(r["story"].as_u64().unwrap());
        let text = s.doc().unwrap().doc.story(sid).unwrap().text.clone();
        assert_eq!(text, "Index\nK\nKerning  1, 2\nL\nLine spacing  See Type: Leading\nT\nType\nLeading  2");
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().paras[6].style, "Index Level 1");
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().paras[7].style, "Index Level 2");
        // Deleting a marked word removes its reference; update regenerates in place.
        s.execute("text.select", &json!({"story": sids[0].0, "anchor": 0, "focus": INDEX_MARK.len_utf8() + 7})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        s.execute("index.update", &json!({})).unwrap();
        let text = s.doc().unwrap().doc.story(sid).unwrap().text.clone();
        assert!(text.contains("Kerning  2\n"), "{text}");
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn a_long_index_flows_onto_new_pages_and_updates_in_place() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Chapter.", "caret": true})).unwrap();
        for i in 0..130 {
            s.execute("index.addReference", &json!({"topic": format!("Term {i}")})).unwrap();
        }
        s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
        let r = s.execute("index.generate", &json!({"page": 2})).unwrap();
        let sid = StoryId(r["story"].as_u64().unwrap());
        let overset = |s: &Session| designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default()).overset_at.is_some();
        let size = |s: &Session| (s.doc().unwrap().doc.page_count(), s.doc().unwrap().doc.story(sid).unwrap().frames.len());
        assert!(!overset(&s));
        let made = size(&s);
        assert!(made.0 > 2, "{made:?}");
        s.execute("index.update", &json!({})).unwrap();
        s.execute("index.generate", &json!({})).unwrap();
        assert_eq!(size(&s), made, "regenerating adds nothing");
        s.doc().unwrap().doc.check().unwrap();
        // One undo step takes the story, its frames and its pages away together.
        for _ in 0..3 {
            s.execute("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(s.doc().unwrap().doc.page_count(), 2);
        assert!(s.doc().unwrap().doc.story(sid).is_none());
    }

    #[test]
    fn a_long_index_stays_off_another_parents_text_but_not_its_own() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Chapter.", "caret": true})).unwrap();
        for i in 0..130 {
            s.execute("index.addReference", &json!({"topic": format!("Term {i}")})).unwrap();
        }
        s.execute("layout.pages.insert", &json!({"count": 7})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        // The same box in the live area of both parents.
        for index in 0..2 {
            let spread = json!({"kind": "parent", "index": index});
            s.execute("frame.create", &json!({"spread": spread, "rect": [100, 100, 300, 200], "content": "unassigned"})).unwrap();
        }
        assert!(s.doc().unwrap().doc.parents.iter().all(|p| p.items.len() == 1));
        s.execute("edit.deselectAll", &json!({})).unwrap();

        // What the index's own page shows behind it is no reason to add pages.
        let r = s.execute("index.generate", &json!({"page": 2})).unwrap();
        assert_eq!((r["overset"].as_bool(), r["pagesAdded"].as_u64()), (Some(false), Some(0)), "{r}");
        s.execute("edit.undo", &json!({})).unwrap();

        s.execute("layout.pages.applyParent", &json!({"pages": [2], "parent": "B"})).unwrap();
        let other = s.doc().unwrap().doc.page(2).unwrap().id;
        let r = s.execute("index.generate", &json!({"page": 2})).unwrap();
        assert_eq!(r["overset"], false, "{r}");
        assert!(r["pagesAdded"].as_u64().unwrap() > 0, "{r}");
        let d = &s.doc().unwrap().doc;
        let frames = &d.story(StoryId(r["story"].as_u64().unwrap())).unwrap().frames;
        assert!(frames.iter().all(|f| d.page(d.page_of_item(*f).unwrap()).unwrap().id != other));
    }

    /// What a long index or contents list made of a parent with boxes.
    #[derive(Debug)]
    struct Outcome {
        /// Pages the index added.
        added: usize,
        /// Some of it is set on the pages that were there.
        used_existing: bool,
        /// Lines of text whose extent meets a parent item drawn behind their page.
        overlaps: usize,
        /// The parent items each added page shows.
        items_on_added: Vec<usize>,
    }

    /// The document a long index is made in.
    #[derive(Clone, Copy)]
    struct Setup {
        facing: bool,
        /// Empty pages after page 2, which the index starts on.
        empty_after: usize,
        /// The parent's boxes are on a hidden layer.
        hidden_layer: bool,
        parent_text: bool,
        /// Index entries to generate.
        entries: usize,
        /// The list is a table of contents of `entries` headings, not an index.
        contents: bool,
        /// Entries added after the list is made, which is then updated in place.
        grow: usize,
        /// A second parent with a box here, applied to pages 3 to 6.
        other_parent: Option<[f64; 4]>,
    }

    const SINGLE: Setup =
        Setup { facing: false, empty_after: 6, hidden_layer: false, parent_text: false, entries: 130, contents: false, grow: 0, other_parent: None };
    const FACING: Setup = Setup { facing: true, ..SINGLE };

    /// A chapter page, page 2 and `empty_after` empty pages after it, all of one parent with a box
    /// at each of `boxes`, then a long index (or contents list) generated on page 2 and, with
    /// `grow`, grown and updated in place. `edit` changes the document first. The overlaps are
    /// found from the composed lines and what each page draws of its parent, not from autoflow.
    fn long_list_over_parent_boxes(setup: Setup, boxes: &[[f64; 4]], edit: impl FnOnce(&mut Document)) -> Outcome {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": setup.facing})).unwrap();
        let headings = |n: usize| (0..n).map(|i| format!("Heading {i}")).collect::<Vec<_>>().join("\n");
        let text = if setup.contents { headings(setup.entries) } else { "Chapter.".to_string() };
        // Contents: tall enough for every heading, as only the text a frame shows is listed.
        let rect = if setup.contents { [72, 20, 400, 780] } else { [72, 72, 400, 300] };
        let r = s.execute("frame.create", &json!({"rect": rect, "content": "text", "text": text, "caret": true})).unwrap();
        let chapter = StoryId(r["story"].as_u64().unwrap());
        if setup.contents {
            s.execute("style.paragraph.create", &json!({"name": "Head", "chars": {"size": 2}})).unwrap();
            s.execute("text.select", &json!({"story": chapter.0, "anchor": 0, "focus": text.len()})).unwrap();
            s.execute("style.paragraph.apply", &json!({"name": "Head"})).unwrap();
        } else {
            for i in 0..setup.entries {
                s.execute("index.addReference", &json!({"topic": format!("Term {i}")})).unwrap();
            }
        }
        s.execute("layout.pages.insert", &json!({"count": setup.empty_after + 1})).unwrap();
        let below = s.doc().unwrap().doc.default_layer();
        let bg = s.execute("layer.new", &json!({"name": "Background"})).unwrap()["id"].as_u64().unwrap();
        for rect in boxes {
            let mut frame = json!({"spread": {"kind": "parent", "index": 0}, "rect": rect, "content": "unassigned"});
            if setup.parent_text {
                frame["content"] = json!("text");
                frame["text"] = json!("Parent text");
            }
            s.execute("frame.create", &frame).unwrap();
        }
        if let Some(rect) = setup.other_parent {
            s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
            s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 1}, "rect": rect, "content": "unassigned"})).unwrap();
            s.execute("layout.pages.applyParent", &json!({"pages": [2, 3, 4, 5], "parent": "B"})).unwrap();
        }
        s.execute("layer.activate", &json!({"id": below.0})).unwrap();
        s.execute("layer.set", &json!({"id": bg, "visible": !setup.hidden_layer})).unwrap();
        s.execute("edit.deselectAll", &json!({})).unwrap();
        s.edit(|d, _| {
            edit(d);
            Ok(())
        })
        .unwrap();
        let before: Vec<_> = (0..s.doc().unwrap().doc.page_count()).map(|p| s.doc().unwrap().doc.page(p).unwrap().id).collect();
        let make = if setup.contents { ("toc.generate", json!({"styles": ["Head"], "page": 2})) } else { ("index.generate", json!({"page": 2})) };
        let mut r = s.execute(make.0, &make.1).unwrap();
        assert_eq!(r["overset"], false, "{r}");
        if setup.grow > 0 {
            // More entries, then the list is updated in place.
            if setup.contents {
                let at = s.doc().unwrap().doc.story(chapter).unwrap().len();
                let more: String = (setup.entries..setup.entries + setup.grow).map(|i| format!("\nHeading {i}")).collect();
                s.execute("story.replaceRange", &json!({"story": chapter.0, "start": at, "end": at, "text": more})).unwrap();
            } else {
                s.execute("text.select", &json!({"story": chapter.0, "anchor": 0, "focus": 0})).unwrap();
                for i in setup.entries..setup.entries + setup.grow {
                    s.execute("index.addReference", &json!({"topic": format!("Term {i}")})).unwrap();
                }
            }
            r = s.execute(if setup.contents { "toc.update" } else { "index.update" }, &json!({})).unwrap();
            assert_eq!(r["overset"], false, "{r}");
        }
        assert_eq!(
            r["entries"].as_u64().unwrap() as usize,
            setup.entries + setup.grow,
            "contents {}, facing {}, {}+{}: {r}",
            setup.contents,
            setup.facing,
            setup.entries,
            setup.grow
        );
        let sid = StoryId(r["story"].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        // Page 2 holds the index frame it began on; the pages after it are what is in question.
        let used_existing = d.story(sid).unwrap().frames.iter().any(|f| before[2..].contains(&d.page(d.page_of_item(*f).unwrap()).unwrap().id));
        // What the renderer draws: not hidden items, on visible layers.
        let drawn = |si: usize, pi: usize| {
            d.shown_parent_items(SpreadRef::Doc(si), pi)
                .into_iter()
                .filter(|p| !p.item.hidden && d.layer(p.item.layer).is_some_and(|l| l.visible))
                .collect::<Vec<_>>()
        };
        let mut overlaps = 0;
        for ft in &designcraft_compose::compose_story(d, sid, &Default::default()).frames {
            let (si, pi) = d.page_loc(d.page_of_item(ft.frame).unwrap()).unwrap();
            let shown = drawn(si, pi);
            for line in ft.lines.iter().filter(|l| !l.range.is_empty()) {
                let (x0, x1) = (line.x0, line.end_x.max(line.x0));
                let (y0, y1) = (line.baseline - line.ascent, line.baseline + line.descent);
                overlaps += usize::from(shown.iter().any(|p| {
                    let b = p.item.bounds();
                    b.x0 + p.dx < x1 && x0 < b.x1 + p.dx && b.y0 < y1 && y0 < b.y1
                }));
            }
        }
        let items_on_added = (0..d.page_count())
            .filter(|p| !before.contains(&d.page(*p).unwrap().id))
            .map(|p| {
                let (si, pi) = d.page_loc(p).unwrap();
                drawn(si, pi).len()
            })
            .collect();
        Outcome { added: d.page_count() - before.len(), used_existing, overlaps, items_on_added }
    }

    fn page_mut(d: &mut Document, page: usize) -> &mut designcraft_doc::Page {
        let (si, pi) = d.page_loc(page).unwrap();
        &mut std::sync::Arc::make_mut(&mut d.spreads[si]).pages[pi]
    }

    fn hide_parent_items_on_page_2(d: &mut Document) {
        page_mut(d, 1).show_parent_items = false;
    }

    const LIVE_BOX: [f64; 4] = [40.0, 100.0, 300.0, 200.0];
    /// Above and below the live area, like a running head and a folio.
    const HEAD: [f64; 4] = [100.0, 10.0, 300.0, 30.0];
    const FOLIO: [f64; 4] = [100.0, 772.0, 300.0, 788.0];
    /// The same two on the right page of a facing parent.
    const HEAD_RIGHT: [f64; 4] = [712.0, 10.0, 912.0, 30.0];
    const FOLIO_RIGHT: [f64; 4] = [712.0, 772.0, 912.0, 788.0];

    #[test]
    fn a_long_index_uses_existing_pages_under_a_head_in_the_margin() {
        let o = long_list_over_parent_boxes(SINGLE, &[HEAD], |_| {});
        assert!(o.added == 0 && o.used_existing && o.overlaps == 0, "{o:?}");
    }

    #[test]
    fn a_long_index_adds_no_pages_under_a_box_every_page_shows() {
        // The index's own page shows it too, and so would a page added: nothing to gain.
        let o = long_list_over_parent_boxes(SINGLE, &[LIVE_BOX], |_| {});
        assert!(o.added == 0 && o.used_existing, "{o:?}");
    }

    #[test]
    fn a_long_index_stays_clear_of_a_parent_box_its_own_page_hides() {
        // Page 2 hides parent items and the pages after it take that over.
        let o = long_list_over_parent_boxes(SINGLE, &[LIVE_BOX], hide_parent_items_on_page_2);
        assert!(o.added > 0 && !o.used_existing && o.overlaps == 0, "{o:?}");
        assert!(o.items_on_added.iter().all(|n| *n == 0), "{o:?}");
    }

    #[test]
    fn a_long_index_keeps_folios_and_heads_on_pages_it_adds_after_a_page_that_hides_them() {
        // Front matter: the page the index starts on hides parent items, nothing in the live area
        // is behind the pages after it, and the pages it adds show their folio and running head.
        for (setup, boxes) in [
            (Setup { empty_after: 0, ..SINGLE }, vec![HEAD, FOLIO]),
            (Setup { empty_after: 0, ..FACING }, vec![HEAD, FOLIO, HEAD_RIGHT, FOLIO_RIGHT]),
        ] {
            let o = long_list_over_parent_boxes(setup, &boxes, hide_parent_items_on_page_2);
            assert!(o.added > 0 && o.overlaps == 0, "{o:?}");
            assert!(o.items_on_added.iter().all(|n| *n == 2), "{o:?}");
        }
    }

    #[test]
    fn a_long_index_hides_the_box_on_added_pages_but_keeps_the_folio() {
        let o = long_list_over_parent_boxes(Setup { empty_after: 0, ..SINGLE }, &[LIVE_BOX, FOLIO], hide_parent_items_on_page_2);
        assert!(o.added > 0 && o.overlaps == 0, "{o:?}");
        assert!(o.items_on_added.iter().all(|n| *n == 0), "{o:?}");
    }

    #[test]
    fn a_long_index_ignores_a_box_on_a_hidden_layer() {
        // Nothing is drawn there, so pages are no better for it: the ones that are there are used.
        let setup = Setup { hidden_layer: true, ..SINGLE };
        let o = long_list_over_parent_boxes(setup, &[LIVE_BOX], hide_parent_items_on_page_2);
        assert!(o.added == 0 && o.used_existing && o.overlaps == 0, "{o:?}");
    }

    #[test]
    fn a_long_index_uses_pages_that_override_the_box_its_own_page_shows() {
        let o = long_list_over_parent_boxes(SINGLE, &[LIVE_BOX], |d| {
            let id = d.parents[0].items[0].id;
            for p in 2..d.page_count() {
                page_mut(d, p).overridden.push(id);
            }
        });
        assert!(o.added == 0 && o.used_existing, "{o:?}");
    }

    #[test]
    fn a_long_index_still_uses_pages_after_a_page_that_overrides_the_box() {
        // Pages the index adds don't take overrides (the local copy they stand for stays on the
        // page), so adding pages would only show the box again: the pages that are there are used.
        let o = long_list_over_parent_boxes(SINGLE, &[LIVE_BOX], |d| {
            let id = d.parents[0].items[0].id;
            page_mut(d, 1).overridden.push(id);
        });
        assert!(o.added == 0 && o.used_existing, "{o:?}");
    }

    #[test]
    fn generated_lists_avoid_parent_text_only_the_facing_side_shows() {
        for contents in [false, true] {
            for empty_after in [0, 6] {
                let setup = Setup { contents, empty_after, parent_text: true, ..FACING };
                let o = long_list_over_parent_boxes(setup, &[MIRRORED[1]], |_| {});
                assert!(o.added > 0 && o.overlaps == 0, "{contents} {empty_after}: {o:?}");
            }
        }
    }

    #[test]
    fn generated_lists_avoid_parent_text_overridden_on_the_start_page() {
        for contents in [false, true] {
            let setup = Setup { contents, parent_text: true, ..SINGLE };
            let o = long_list_over_parent_boxes(setup, &[LIVE_BOX], |d| {
                let id = d.parents[0].items[0].id;
                page_mut(d, 1).overridden.push(id);
            });
            assert!(o.added > 0 && !o.used_existing && o.overlaps == 0, "{contents}: {o:?}");
        }
    }

    #[test]
    fn generated_lists_distinguish_shared_parent_text_from_a_different_facing_item() {
        let single = Setup { parent_text: true, ..SINGLE };
        let shared = long_list_over_parent_boxes(single, &[LIVE_BOX], |_| {});
        assert!(shared.used_existing && shared.added == 0, "{shared:?}");
        let hidden = long_list_over_parent_boxes(single, &[LIVE_BOX], hide_parent_items_on_page_2);
        assert!(hidden.added > 0 && !hidden.used_existing && hidden.overlaps == 0, "{hidden:?}");
        let overridden = long_list_over_parent_boxes(single, &[LIVE_BOX], |d| {
            hide_parent_items_on_page_2(d);
            let id = d.parents[0].items[0].id;
            for pg in 2..d.page_count() {
                page_mut(d, pg).overridden.push(id);
            }
        });
        assert!(overridden.used_existing && overridden.added == 0 && overridden.overlaps == 0, "{overridden:?}");
        let facing = Setup { facing: true, ..single };
        let margin = long_list_over_parent_boxes(facing, &[HEAD_RIGHT], |_| {});
        assert!(margin.used_existing && margin.added == 0 && margin.overlaps == 0, "{margin:?}");
        let different = long_list_over_parent_boxes(facing, &[HEAD, MIRRORED[1]], |_| {});
        assert!(different.added > 0 && different.overlaps == 0, "{different:?}");
    }

    /// Letter pages are 612 wide: of a facing parent's two pages, the left one has a box at x 40
    /// and the right one a different box at x 652.
    const MIRRORED: [[f64; 4]; 2] = [LIVE_BOX, [652.0, 100.0, 900.0, 200.0]];
    /// The same box on both sides: x 40 to 300 from each page's left edge.
    const EQUAL_OUTLINES: [[f64; 4]; 2] = [LIVE_BOX, [652.0, 100.0, 912.0, 200.0]];

    #[test]
    fn generated_lists_avoid_a_facing_outline_wider_than_the_margin_one() {
        // Both start 10 from the page's left edge; only the right one reaches the text.
        let boxes = [[10.0, 100.0, 30.0, 200.0], [622.0, 100.0, 900.0, 200.0]];
        let mut failed = Vec::new();
        for contents in [false, true] {
            for empty_after in [0, 6] {
                let o = long_list_over_parent_boxes(Setup { contents, empty_after, ..FACING }, &boxes, |_| {});
                if !(o.added > 0 && o.overlaps == 0) {
                    failed.push(format!("contents {contents}, empty after {empty_after}: {o:?}"));
                }
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn a_long_index_does_not_share_facing_outlines_that_differ() {
        fn left(d: &mut Document) -> &mut designcraft_doc::Item {
            std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut d.parents[0]).items[0])
        }
        let cases: [(&str, [[f64; 4]; 2], fn(&mut Document)); 7] = [
            ("right edge", MIRRORED, |_| {}),
            ("stroke", EQUAL_OUTLINES, |d| left(d).stroke = designcraft_doc::Stroke::none()),
            ("shape", EQUAL_OUTLINES, |d| {
                let item = left(d);
                item.path = designcraft_geom::shapes::ellipse(item.path.bounds().unwrap());
                item.shape = designcraft_doc::Shape::Oval;
            }),
            ("corners", EQUAL_OUTLINES, |d| left(d).corners.corners[0].shape = designcraft_geom::corners::CornerShape::Rounded),
            ("opacity", EQUAL_OUTLINES, |d| left(d).opacity = 0.5),
            ("effects", EQUAL_OUTLINES, |d| left(d).effects.drop_shadow.on = true),
            ("blend", EQUAL_OUTLINES, |d| left(d).blend = designcraft_color::BlendMode::Multiply),
        ];
        let mut failed = Vec::new();
        for (name, boxes, edit) in cases {
            // The start page shows its own box, so only the added pages are in question.
            let o = long_list_over_parent_boxes(FACING, &boxes, edit);
            if o.added == 0 {
                failed.push(format!("{name}: {o:?}"));
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn a_long_index_uses_pages_that_show_the_mirrored_boxes_a_new_page_would() {
        let o = long_list_over_parent_boxes(FACING, &EQUAL_OUTLINES, |_| {});
        assert!(o.added == 0 && o.used_existing, "{o:?}");
    }

    #[test]
    fn a_long_index_stays_clear_of_mirrored_boxes_its_own_page_hides() {
        let o = long_list_over_parent_boxes(FACING, &MIRRORED, hide_parent_items_on_page_2);
        assert!(o.added > 0 && !o.used_existing && o.overlaps == 0, "{o:?}");
    }

    /// Only the right page of the parent has a box: the pages the index adds to the left of it
    /// have nothing in the way, and must not make the pages after them look free.
    #[test]
    fn a_long_index_stays_clear_of_a_box_only_a_right_page_shows_when_its_own_page_hides_it() {
        for entries in [200, 260, 400] {
            let o = long_list_over_parent_boxes(Setup { entries, ..FACING }, &[MIRRORED[1]], hide_parent_items_on_page_2);
            assert!(o.added > 0 && o.overlaps == 0, "{entries} entries: {o:?}");
        }
    }

    /// A list that grew and was updated in place starts on the same page it did: what that page
    /// hides still decides what the pages after it may show, whatever the pages an earlier run
    /// added show.
    #[test]
    fn an_updated_list_that_grew_stays_clear_of_a_box_its_first_page_hides() {
        for contents in [false, true] {
            for (facing, boxes) in [(true, vec![MIRRORED[1]]), (true, MIRRORED.to_vec()), (false, vec![LIVE_BOX])] {
                for empty_after in [0, 6] {
                    for (entries, grow) in [(130, 130), (100, 60)] {
                        let setup = Setup { facing, empty_after, entries, grow, contents, ..SINGLE };
                        let o = long_list_over_parent_boxes(setup, &boxes, hide_parent_items_on_page_2);
                        let what = format!(
                            "contents {contents}, facing {facing}, {} boxes, {empty_after} empty after, {entries}+{grow}: {o:?}",
                            boxes.len()
                        );
                        assert!(o.added > 0 && o.overlaps == 0, "{what}");
                    }
                }
            }
        }
    }

    /// The list starts on a page that shows the box, and only a later page it fills hides it: the
    /// pages added after those must hide it too. Taking the first page the list fills alone would
    /// lose that (the last page's choice, as before, does not).
    #[test]
    fn an_updated_list_keeps_what_a_later_page_of_it_hides() {
        let setup = Setup { facing: true, empty_after: 2, entries: 61, grow: 141, ..SINGLE };
        let o = long_list_over_parent_boxes(setup, &[MIRRORED[1], FOLIO], |d| page_mut(d, 2).show_parent_items = false);
        assert!(o.added > 0 && o.overlaps == 0, "{o:?}");
    }

    /// Two parents: the pages the list fills hide each parent's items, and the pages after them,
    /// of either parent, must hide them too. What the first page hides (parent A) says nothing
    /// about parent B. Taking the first page the list fills alone would lose that (the last
    /// page's choice, as before, does not).
    #[test]
    fn an_updated_list_keeps_what_pages_of_each_parent_hide() {
        let setup = Setup { facing: true, empty_after: 4, entries: 64, grow: 166, other_parent: Some([60.0, 520.0, 340.0, 600.0]), ..SINGLE };
        let o = long_list_over_parent_boxes(setup, &[MIRRORED[1], [60.0, 400.0, 340.0, 460.0]], |d| {
            for p in 1..4 {
                page_mut(d, p).show_parent_items = false;
            }
        });
        assert!(o.added > 0 && o.overlaps == 0, "{o:?}");
    }

    /// An update that changes nothing leaves the frames and pages of a list as the first run made them.
    #[test]
    fn an_update_that_changes_nothing_leaves_the_frames_alone() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": true})).unwrap();
        s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Chapter.", "caret": true})).unwrap();
        for i in 0..130 {
            s.execute("index.addReference", &json!({"topic": format!("Term {i}")})).unwrap();
        }
        s.execute("layout.pages.insert", &json!({"count": 7})).unwrap();
        s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": MIRRORED[1], "content": "unassigned"})).unwrap();
        s.edit(|d, _| {
            hide_parent_items_on_page_2(d);
            Ok(())
        })
        .unwrap();
        let r = s.execute("index.generate", &json!({"page": 2})).unwrap();
        let sid = StoryId(r["story"].as_u64().unwrap());
        let shape = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            (d.page_count(), d.story(sid).unwrap().frames.iter().map(|f| d.page_of_item(*f)).collect::<Vec<_>>())
        };
        let made = shape(&s);
        let r = s.execute("index.update", &json!({})).unwrap();
        assert_eq!((r["pagesAdded"].as_u64(), shape(&s)), (Some(0), made));
    }

    /// Blank pages the index left in the middle of the document: they hold an empty frame of it.
    fn blank_index_pages(d: &Document, sid: StoryId, added: &[designcraft_doc::PageId]) -> usize {
        let cs = designcraft_compose::compose_story(d, sid, &Default::default());
        (0..d.page_count())
            .filter(|p| added.contains(&d.page(*p).unwrap().id))
            .filter(|p| !cs.frames.iter().any(|ft| d.page_of_item(ft.frame) == Some(*p) && !ft.range.is_empty()))
            .count()
    }

    #[test]
    fn an_entry_that_fits_only_on_a_taller_page_leaves_no_blank_pages_behind() {
        for ordinary in [0, 40] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
            s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Chapter.", "caret": true})).unwrap();
            for i in 0..ordinary {
                s.execute("index.addReference", &json!({"topic": format!("Term {i:02}")})).unwrap();
            }
            s.execute("index.addReference", &json!({"topic": "Zed > Giant"})).unwrap();
            s.execute("style.paragraph.create", &json!({"name": "Index Level 2", "chars": {"size": 700}})).unwrap();
            // Page 2 holds something else, so pages are added after page 1; page 3 is a much taller
            // page that nothing else is on, and the last entry fits only there.
            s.execute("frame.create", &json!({"spread": 1, "rect": [72, 72, 200, 200], "content": "unassigned"})).unwrap();
            s.execute("layout.pageSize", &json!({"pages": [3], "height": 1000})).unwrap();
            s.execute("edit.deselectAll", &json!({})).unwrap();
            let before: Vec<_> = (0..3).map(|p| s.doc().unwrap().doc.page(p).unwrap().id).collect();
            let r = s.execute("index.generate", &json!({"page": 1, "rect": [72, 72, 400, 80], "title": "", "sectionHeadings": false})).unwrap();
            assert_eq!(r["overset"].as_bool(), Some(false), "{ordinary}: {r}");
            let d = &s.doc().unwrap().doc;
            let sid = StoryId(r["story"].as_u64().unwrap());
            let added: Vec<_> = (0..d.page_count()).map(|p| d.page(p).unwrap().id).filter(|id| !before.contains(id)).collect();
            assert_eq!(blank_index_pages(d, sid, &added), 0, "{ordinary} ordinary entries: {r}");
            assert_eq!(added.len() as u64, r["pagesAdded"].as_u64().unwrap(), "{r}");
        }
    }

    #[test]
    fn index_entry_skips_short_pages_for_a_tall_one() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 6, "facingPages": false})).unwrap();
        s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Chapter.", "caret": true})).unwrap();
        s.execute("index.addReference", &json!({"topic": "Giant"})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Index Level 1", "chars": {"size": 200}})).unwrap();
        // Pages 2 to 5 are too short for the entry; page 6 holds it.
        s.execute("layout.pageSize", &json!({"pages": [2, 3, 4, 5], "height": 250})).unwrap();
        let r = s.execute("index.generate", &json!({"page": 1, "rect": [72, 72, 400, 80], "title": "", "sectionHeadings": false})).unwrap();
        let d = &s.doc().unwrap().doc;
        let frames = &d.story(StoryId(r["story"].as_u64().unwrap())).unwrap().frames;
        assert_eq!((r["overset"].as_bool(), r["pagesAdded"].as_u64()), (Some(false), Some(0)), "{r}");
        assert_eq!(d.page_of_item(*frames.last().unwrap()), Some(5), "the entry is set on the tall page");
    }

    #[test]
    fn index_text_no_page_can_hold_after_earlier_entries_filled_pages_adds_nothing() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
        s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Chapter.", "caret": true})).unwrap();
        for i in 0..40 {
            s.execute("index.addReference", &json!({"topic": format!("Term {i:02}")})).unwrap();
        }
        s.execute("index.addReference", &json!({"topic": "Zed > Giant"})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Index Level 2", "chars": {"size": 1296}})).unwrap();
        // Page 2 holds something else, so pages are added after page 1; page 3 is a taller page
        // that nothing else is on, and the last entry fits on none of them.
        s.execute("frame.create", &json!({"spread": 1, "rect": [72, 72, 200, 200], "content": "unassigned"})).unwrap();
        s.execute("layout.pageSize", &json!({"pages": [3], "height": 1000})).unwrap();
        s.execute("edit.deselectAll", &json!({})).unwrap();
        let pages = s.doc().unwrap().doc.page_count();
        let r = s.execute("index.generate", &json!({"page": 1, "rect": [72, 72, 400, 80], "title": "", "sectionHeadings": false})).unwrap();
        assert_eq!((r["overset"].as_bool(), r["pagesAdded"].as_u64()), (Some(true), Some(0)), "{r}");
        assert_eq!(s.doc().unwrap().doc.page_count(), pages);
    }

    #[test]
    fn index_text_no_page_can_hold_stays_overset_without_adding_pages() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Chapter.", "caret": true})).unwrap();
        s.execute("index.addReference", &json!({"topic": "Giant"})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Index Level 1", "chars": {"size": 1200}})).unwrap();
        let r = s.execute("index.generate", &json!({"page": 1})).unwrap();
        assert_eq!((r["overset"].as_bool(), r["pagesAdded"].as_u64()), (Some(true), Some(0)), "{r}");
        assert_eq!(s.doc().unwrap().doc.page_count(), 1);
    }

    /// A sort-as value typed in the form arrives as text; the index lists the topic where its sort key puts it.
    #[test]
    fn sort_as_text_orders_the_entry_at_every_level() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let sp = s.doc().unwrap().doc.page_loc(0).unwrap().0;
        let r = s.execute("frame.create", &json!({"spread": sp, "rect": [72, 72, 400, 300], "content": "text", "text": "Names."})).unwrap();
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        // By text "Gabriel…" precedes "Isabel…", "Ana" precedes "Zoe"; by sort key the order flips.
        let refs = [
            json!({"topic": "Gabriel García Márquez", "sort": "García Márquez"}),
            json!({"topic": "Isabel Allende", "sort": ["Allende"]}),
            json!({"topic": "Writers > Zoe Adams > Ana Brown", "sort": " > Adams > Brown"}),
            json!({"topic": "Writers > Ana Zed", "sort": "> Zed"}),
            // The form sends typed `true` as a boolean; it is still the key.
            json!({"topic": "Beta", "sort": true}),
        ];
        for p in &refs {
            s.execute("index.addReference", p).unwrap();
        }
        let listed = s.execute("index.list", &json!({})).unwrap();
        assert_eq!(listed[0]["sort"], json!(["García Márquez"]));
        assert_eq!(listed[2]["sort"], json!(["", "Adams", "Brown"]));
        let r = s.execute("index.generate", &json!({"title": "", "sectionHeadings": false})).unwrap();
        let text = s.doc().unwrap().doc.story(StoryId(r["story"].as_u64().unwrap())).unwrap().text.clone();
        let at = |needle: &str| text.find(needle).unwrap_or_else(|| panic!("{needle} in {text}"));
        assert!(at("Isabel Allende") < at("Gabriel García Márquez"), "{text}");
        assert!(at("Zoe Adams") < at("Ana Zed"), "{text}");
        assert_eq!(listed[4]["sort"], json!(["true"]));
    }
}
