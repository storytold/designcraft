//! Type on a Path: a story set along any path (lines, curves, shapes), with Type on a Path
//! Options (start, flip, alignment) and Delete Type from Path.

use designcraft_doc::{Content, ItemId, PathAlign, PathType, Selection, Story, StoryId, TextFrame, TextSel};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "type.onPath",
            "Type on a Path",
            [],
            None,
            "{id: path, text?, start?: distance along the path, flip?, align?: baseline|ascender|descender|center} → {story} — the text cursor goes into it",
            has_doc,
            on_path
        ),
        cmd!(
            "type.pathOptions",
            "Type on a Path Options…",
            ["Type", "Type on a Path"],
            None,
            "{id?, start?, end?: distance along the path or null (the path's end), flip?, align?: baseline|ascender|descender|center, delete?: true (Delete Type from Path)} — start and end are the brackets: start ≤ end, both on the path",
            has_doc,
            path_options
        ),
    ]
}

fn align_param(p: &Value) -> Result<Option<PathAlign>> {
    p.get("align").map(|v| serde_json::from_value(v.clone()).map_err(|e| bad("type.onPath", format!("align: {e}")))).transpose()
}

fn on_path(s: &mut Session, p: &Value) -> Result<Value> {
    let id = super::id_param(p, "id").ok_or_else(|| bad("type.onPath", "missing id"))?;
    let text = super::text_param(p, "text");
    let mut pt = PathType {
        start: p.get("start").and_then(Value::as_f64).unwrap_or(0.0).max(0.0),
        flip: p.get("flip").and_then(Value::as_bool).unwrap_or(false),
        ..Default::default()
    };
    if let Some(a) = align_param(p)? {
        pt.align = a;
    }
    s.edit(|d, sel| {
        let it = d.item(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        match &it.content {
            Content::Unassigned => {}
            Content::Text(_) => return Err(bad("type.onPath", "the object already holds text")),
            _ => return Err(bad("type.onPath", "type goes on empty paths, lines and shapes")),
        }
        let sid = StoryId(d.alloc());
        let mut st = Story::with_text(sid, &text, Default::default());
        st.direction = d.new_story_direction();
        st.frames = vec![id];
        d.stories.insert(sid, std::sync::Arc::new(st));
        let it = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        let mut tf = TextFrame { story: sid, options: Default::default() };
        tf.options.path = Some(pt);
        it.content = Content::Text(tf);
        *sel = Selection::default();
        let end = text.len();
        sel.text = Some(TextSel { story: sid, anchor: end, focus: end, cell: None, frame: Some(id) });
        Ok(json!({"story": sid.0}))
    })
}

fn path_options(s: &mut Session, p: &Value) -> Result<Value> {
    let id: ItemId = match super::id_param(p, "id") {
        Some(i) => i,
        None => {
            let st = s.doc()?;
            st.selection
                .items
                .first()
                .copied()
                .or_else(|| st.selection.text.and_then(|t| st.doc.story(t.story)?.frames.first().copied()))
                .ok_or_else(|| bad("type.pathOptions", "select type on a path"))?
        }
    };
    let align = align_param(p)?;
    let delete = p.get("delete").and_then(Value::as_bool).unwrap_or(false);
    let p = p.clone();
    s.edit(|d, sel| {
        let it = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        let len = designcraft_geom::warp::PathWarp::new(&it.path.to_bezpath(), false).length();
        let Content::Text(tf) = &mut it.content else { return Err(bad("type.pathOptions", "not type on a path")) };
        let Some(pt) = tf.options.path.as_mut() else { return Err(bad("type.pathOptions", "not type on a path")) };
        if delete {
            let sid = tf.story;
            it.content = Content::Unassigned;
            super::object::leave_story(d, sid, id);
            sel.text = None;
            return Ok(json!({"deleted": true}));
        }
        if let Some(v) = p.get("start").and_then(Value::as_f64).filter(|v| v.is_finite()) {
            pt.start = v.max(0.0).min(len);
        }
        match p.get("end") {
            Some(Value::Null) => pt.end = None,
            Some(v) => {
                let e = v.as_f64().filter(|v| v.is_finite()).ok_or_else(|| bad("type.pathOptions", "end: a distance or null"))?;
                pt.end = (e < len - 0.01).then_some(e.max(0.0));
            }
            None => {}
        }
        // The brackets can't cross: the one being moved stops at the other.
        if let Some(e) = pt.end
            && pt.start > e
        {
            if p.get("end").is_some() {
                pt.end = Some(pt.start);
            } else {
                pt.start = e;
            }
        }
        if let Some(v) = p.get("flip").and_then(Value::as_bool) {
            pt.flip = v;
        }
        if let Some(a) = align {
            pt.align = a;
        }
        Ok(json!({"start": pt.start, "end": pt.end, "flip": pt.flip, "align": pt.align}))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn type_on_a_path_renders_along_the_path() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        // A vertical line: the text must run down it, not across.
        let id = s.execute("line.create", &json!({"a": [300, 100], "b": [300, 600]})).unwrap()["id"].as_u64().unwrap();
        let r = s.execute("type.onPath", &json!({"id": id, "text": "Along the line we go"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let d = s.doc().unwrap().doc.clone();
        let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
        assert!(cs.overset_at.is_none());
        let it = d.item(designcraft_doc::ItemId(id)).unwrap();
        let designcraft_doc::Content::Text(tf) = &it.content else { panic!() };
        let glyphs = designcraft_compose::path_glyphs(&cs, &cs.frames[0], &it.path.to_bezpath(), tf.options.path.as_ref().unwrap());
        let b = glyphs.iter().map(|(_, bp)| designcraft_geom::kurbo::Shape::bounding_box(bp)).reduce(|a, b| a.union(b)).unwrap();
        assert!(b.height() > b.width() * 3.0, "runs down the line: {b:?}");
        assert!(b.x0 > 280.0 && b.x1 < 320.0);
        // Typing at the cursor adds to it; options; delete.
        s.execute("text.insert", &json!({"text": "!"})).unwrap();
        assert!(s.doc().unwrap().doc.story(sid).unwrap().text.ends_with('!'));
        let r = s.execute("type.pathOptions", &json!({"id": id, "start": 20, "flip": true, "align": "center"})).unwrap();
        assert_eq!(r["align"], "center");
        // Too much text oversets (one line only).
        s.execute("text.insert", &json!({"text": " more words".repeat(60)})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(designcraft_compose::compose_story(&d, sid, &Default::default()).overset_at.is_some());
        s.execute("type.pathOptions", &json!({"id": id, "delete": true})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.story(sid).is_none());
        assert!(matches!(d.item(designcraft_doc::ItemId(id)).unwrap().content, designcraft_doc::Content::Unassigned));
        // Rendered output has ink along the line.
        let mut s2 = Session::new();
        s2.execute("file.new", &json!({})).unwrap();
        let id = s2.execute("line.create", &json!({"a": [100, 300], "b": [500, 300]})).unwrap()["id"].as_u64().unwrap();
        s2.execute("object.stroke", &json!({"ids": [id], "swatch": "[None]"})).unwrap();
        s2.execute("type.onPath", &json!({"id": id, "text": "MMMMMMMM"})).unwrap();
        let d = s2.doc().unwrap().doc.clone();
        let mut rr = designcraft_render::Renderer::new();
        rr.threads = 0;
        let img = rr.render_page(&d, &s2.cache, 0, 1.0, false, &Default::default()).unwrap();
        let ink = (100..200).filter(|&x| img.pixel(x, 295)[0] < 128).count();
        assert!(ink > 8, "glyphs sit on the line: {ink}");
        assert_eq!((100..200).filter(|&x| img.pixel(x, 306)[0] < 128).count(), 0, "nothing hangs below the baseline");
        let pdf = designcraft_pdf::export_pdf(&d, &s2.cache, &Default::default()).unwrap();
        assert!(pdf.len() > 1000);
    }

    #[test]
    fn the_brackets_set_where_the_text_starts_and_ends() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("line.create", &json!({"a": [100, 300], "b": [500, 300]})).unwrap()["id"].as_u64().unwrap();
        let r = s.execute("type.onPath", &json!({"id": id, "text": "Sixteen letters!"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let overset = |s: &Session| designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default()).overset_at.is_some();
        let undo = s.doc().unwrap().history.undo.len();
        assert!(!overset(&s));
        // The end bracket close to the start: the text no longer fits, and is overset.
        let r = s.execute("type.pathOptions", &json!({"id": id, "start": 50, "end": 70})).unwrap();
        assert_eq!((r["start"].as_f64(), r["end"].as_f64()), (Some(50.0), Some(70.0)));
        assert!(overset(&s));
        assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1, "one undo step");
        // Brackets can't cross: the start stops at the end, the end at the start.
        let r = s.execute("type.pathOptions", &json!({"id": id, "start": 90})).unwrap();
        assert_eq!(r["start"].as_f64(), Some(70.0));
        let r = s.execute("type.pathOptions", &json!({"id": id, "start": 10, "end": 5})).unwrap();
        assert_eq!((r["start"].as_f64(), r["end"].as_f64()), (Some(10.0), Some(10.0)));
        // Past the path, or null: the path's end again; the start stays on the path.
        let r = s.execute("type.pathOptions", &json!({"id": id, "end": 1000})).unwrap();
        assert!(r["end"].is_null());
        let r = s.execute("type.pathOptions", &json!({"id": id, "end": 200})).unwrap();
        assert_eq!(r["end"].as_f64(), Some(200.0));
        let r = s.execute("type.pathOptions", &json!({"id": id, "end": null, "start": 5000})).unwrap();
        assert_eq!((r["start"].as_f64(), r["end"].is_null()), (Some(400.0), true));
        assert!(s.execute("type.pathOptions", &json!({"id": id, "end": "far"})).is_err());
        // Saved with the document.
        let d = s.doc().unwrap().doc.clone();
        let back = crate::cmd::file_from(&crate::cmd::file_bytes(&d).unwrap()).unwrap();
        let path = |d: &designcraft_doc::Document| d.item(designcraft_doc::ItemId(id)).unwrap().text_frame().unwrap().options.path.clone();
        assert_eq!(path(&back), path(&d));
    }

    #[test]
    fn the_type_tool_clicks_and_selects_along_a_curved_path() {
        for flip in [false, true] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            // An arch: up from (100, 400) over (300, 200) and down to (500, 400).
            let id = s
                .execute("path.create", &json!({"anchors": [{"p": [100, 400], "out": [100, 250]}, {"p": [300, 200], "in": [200, 200], "out": [400, 200]}, {"p": [500, 400], "in": [500, 250]}]}))
                .unwrap()["id"]
                .as_u64()
                .unwrap();
            let r = s.execute("type.onPath", &json!({"id": id, "text": "AAAA BBBB CCCC DDDD EEEE FFFF GGGG", "flip": flip})).unwrap();
            let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
            // Where each glyph sits on the path, from the composed line.
            let d = s.doc().unwrap().doc.clone();
            let it = d.item(designcraft_doc::ItemId(id)).unwrap();
            let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
            let ft = &cs.frames[0];
            let map = designcraft_compose::PathTextMap::new(it, ft).unwrap();
            let l = &ft.lines[0];
            let glyph = |byte: usize| l.glyphs.iter().find(|g| g.byte == byte).unwrap();
            let on_path = |byte: usize| {
                let g = glyph(byte);
                // A little outside the path, as a click near the letter would be.
                map.to_path(designcraft_geom::Point::new(g.x + g.adv * 0.3, l.baseline - 4.0))
            };
            // A click by the first C (byte 10), on the curve: the caret goes there.
            let p = on_path(10);
            let r = s.execute("text.placeCaret", &json!({"frame": id, "point": [p.x, p.y]})).unwrap();
            assert_eq!(r["pos"], 10, "flip={flip}: {r}");
            // Dragging to the first E (byte 20) selects C to D.
            let q = on_path(20);
            s.execute("text.extendTo", &json!({"frame": id, "point": [q.x, q.y]})).unwrap();
            let t = s.doc().unwrap().selection.text.unwrap();
            assert_eq!(t.range(), 10..20, "flip={flip}");
            // A double-click on a word (its first click places the caret) selects it.
            let w = on_path(16);
            s.execute("text.select", &json!({"story": sid.0, "anchor": 0})).unwrap();
            s.execute("text.selectWord", &json!({"frame": id, "point": [w.x, w.y]})).unwrap();
            assert_eq!(s.doc().unwrap().selection.text.unwrap().range(), 15..19, "flip={flip}");
            // A click on a letter, above the path, hits the frame (the type tool's hit test).
            let above = map.to_path(designcraft_geom::Point::new(glyph(10).x, l.baseline - l.ascent * 0.7));
            let sp = s.doc().unwrap().doc.clone();
            assert_eq!(
                sp.hit_item(0, sp.parent_xf(&sp.find(designcraft_doc::ItemId(id)).unwrap()) * above, 1.0),
                Some(designcraft_doc::ItemId(id)),
                "flip={flip}"
            );
            // The map runs both ways along the path.
            let back = map.to_line(map.to_path(designcraft_geom::Point::new(123.0, l.baseline)));
            assert!((back.x - 123.0).abs() < 0.01, "{back:?}");
        }
    }

    /// Type on a path, the text frames it is threaded with, and the story they share.
    struct Thread {
        s: Session,
        path: u64,
        frames: Vec<u64>,
        sid: designcraft_doc::StoryId,
    }

    /// Type on a path threaded with text frames: `at` is its place in the thread, `others` how many
    /// text frames there are. Every frame holds a paragraph of its own before they are threaded.
    fn threaded(at: usize, others: usize) -> Thread {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let path = s.execute("line.create", &json!({"a": [72, 100], "b": [500, 100]})).unwrap()["id"].as_u64().unwrap();
        s.execute("type.onPath", &json!({"id": path, "text": "Words along the path"})).unwrap();
        let mut frames = Vec::new();
        for k in 0..others {
            let y = 200 + 150 * k;
            let r = s.execute("frame.create", &json!({"rect": [72, y, 400, y + 100], "content": "text", "text": format!("Frame text {k}")}));
            frames.push(r.unwrap()["id"].as_u64().unwrap());
        }
        let mut order = frames.clone();
        order.insert(at, path);
        for w in order.windows(2) {
            s.execute("text.thread", &json!({"from": w[0], "to": w[1]})).unwrap();
        }
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(path)).unwrap().text_frame().unwrap().story;
        let ids: Vec<u64> = s.doc().unwrap().doc.story(sid).unwrap().frames.iter().map(|f| f.0).collect();
        assert_eq!(ids, order);
        Thread { s, path, frames, sid }
    }

    /// Where the path can sit in a thread: first, last, and between two frames.
    const PLACES: [(usize, usize); 3] = [(0, 1), (1, 1), (1, 2)];

    fn doc_json(s: &Session) -> serde_json::Value {
        serde_json::to_value(&s.doc().unwrap().doc).unwrap()
    }

    fn undo_depth(s: &Session) -> usize {
        s.doc().unwrap().history.undo.len()
    }

    #[test]
    fn deleting_threaded_path_type_keeps_the_text_in_the_other_frames() {
        for (at, others) in PLACES {
            let Thread { mut s, path, frames, sid } = threaded(at, others);
            let text = s.doc().unwrap().doc.story(sid).unwrap().text.clone();
            let before = doc_json(&s);
            let steps = undo_depth(&s);
            s.execute("type.pathOptions", &json!({"id": path, "delete": true})).unwrap();
            let d = s.doc().unwrap().doc.clone();
            d.check().unwrap();
            let it = d.item(designcraft_doc::ItemId(path)).unwrap();
            assert!(matches!(it.content, designcraft_doc::Content::Unassigned), "place {at} of {others}: the path stays, without type");
            let st = d.story(sid).unwrap_or_else(|| panic!("place {at} of {others}: the story is gone"));
            assert_eq!(st.text, text, "place {at} of {others}");
            assert_eq!(st.frames.iter().map(|f| f.0).collect::<Vec<_>>(), frames, "place {at} of {others}");
            for f in &frames {
                assert_eq!(d.item(designcraft_doc::ItemId(*f)).unwrap().text_frame().map(|t| t.story), Some(sid));
            }
            // The words that were on the path are set in the frames that are left.
            let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
            assert!(cs.overset_at.is_none(), "place {at} of {others}");
            let words = text.find("Words").unwrap();
            assert!(cs.frames.iter().any(|f| f.range.contains(&words) && frames.contains(&f.frame.0)), "place {at} of {others}");
            // One step back is the document as it was, and forward again the same result.
            let after = doc_json(&s);
            assert_eq!(undo_depth(&s), steps + 1);
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(doc_json(&s), before, "place {at} of {others}: undo");
            s.execute("edit.redo", &json!({})).unwrap();
            assert_eq!(doc_json(&s), after, "place {at} of {others}: redo");
        }
    }

    #[test]
    fn what_points_into_a_threaded_story_survives_deleting_its_path_type() {
        for (at, others) in PLACES {
            let Thread { mut s, path, sid, .. } = threaded(at, others);
            let words = s.doc().unwrap().doc.story(sid).unwrap().text.find("Words").unwrap();
            s.execute("text.select", &json!({"story": sid.0, "anchor": words, "focus": words + 5})).unwrap();
            s.execute("hyperlink.create", &json!({"url": "https://example.com"})).unwrap();
            let csv = crate::cmd::base64_encode(b"name\nAda\n");
            s.execute("data.source.select", &json!({"bytes": csv, "name": "people.csv"})).unwrap();
            s.execute("data.placeholder.add", &json!({"field": "name", "story": sid.0, "at": words + 5})).unwrap();
            // A cross-reference in another story to the paragraph on the path.
            let note = s.execute("frame.create", &json!({"rect": [72, 600, 400, 700], "content": "text", "text": "See "})).unwrap();
            s.execute("text.select", &json!({"story": note["story"], "anchor": 4})).unwrap();
            let target = s.doc().unwrap().doc.story(sid).unwrap().text[words..].split('\n').next().unwrap().to_string();
            s.execute("xref.insert", &json!({"paragraph": target})).unwrap();
            let refs = |s: &Session| {
                let d = &s.doc().unwrap().doc;
                let note = d.story(designcraft_doc::StoryId(note["story"].as_u64().unwrap())).unwrap();
                let anchor = d.find_anchor(note.xrefs[0].target).map(|(story, _)| story);
                (json!([d.hyperlinks, d.data_merge.placeholders, note.text, note.xrefs]), anchor)
            };
            let before = refs(&s);
            assert_eq!(before.1, Some(sid));
            s.execute("type.pathOptions", &json!({"id": path, "delete": true})).unwrap();
            assert_eq!(refs(&s), before, "place {at} of {others}");
            let d = s.doc().unwrap().doc.clone();
            d.check().unwrap();
            let back = crate::cmd::file_from(&crate::cmd::file_bytes(&d).unwrap()).unwrap();
            assert_eq!(back.hyperlinks, d.hyperlinks);
            assert_eq!(back.story(sid).map(|st| &st.text), d.story(sid).map(|st| &st.text));
        }
    }

    #[test]
    fn deleting_path_type_leaves_no_selection_in_it_and_undo_brings_the_caret_back() {
        // Threaded, and alone on its path.
        for (at, others) in PLACES.into_iter().chain([(0, 0)]) {
            let Thread { mut s, path, sid, .. } = threaded(at, others);
            let words = s.doc().unwrap().doc.story(sid).unwrap().text.find("Words").unwrap();
            s.execute("text.select", &json!({"story": sid.0, "anchor": words + 2})).unwrap();
            let caret = s.doc().unwrap().selection.clone();
            let before = doc_json(&s);
            s.execute("type.pathOptions", &json!({"id": path, "delete": true})).unwrap();
            assert!(s.doc().unwrap().selection.text.is_none());
            assert_eq!(s.doc().unwrap().doc.story(sid).is_some(), others > 0, "only a story with no frame left goes");
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(doc_json(&s), before);
            assert_eq!(s.doc().unwrap().selection, caret);
        }
    }
}
