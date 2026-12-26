//! Type › Hyperlinks & Cross-References: text anchors, cross-references and their formats.

use designcraft_doc::{CrossRef, StoryId, TextSel, XrefFormat};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "xref.insert",
            "Insert Cross-Reference…",
            ["Type", "Hyperlinks & Cross-References"],
            None,
            "{anchor? | paragraph?: text to find (first paragraph containing it) | story?: with para? | para?: 0-based paragraph of `story`, format?: name (default Full Paragraph & Page Number)} — at the insertion point; the text updates itself as the destination moves",
            in_story_text,
            insert
        ),
        cmd!(
            "anchor.create",
            "New Hyperlink Destination…",
            ["Type", "Hyperlinks & Cross-References"],
            None,
            "{name} — a text anchor at the insertion point; the name is the document's, so it must not be one another anchor already has",
            in_story_text,
            create_anchor
        ),
        cmd!(query "xref.list", "Cross-References", [], None, "{} → [{story, pos, target, format, text}]", has_doc, list),
        cmd!(
            query "anchor.list",
            "Text Anchors",
            [],
            None,
            "{path?: a .designcraft file whose anchors to list (read without opening it; a relative or local absolute path, no network share or URL; default the active document)} → [{id, name, story, pos, page}]",
            super::always,
            list_anchors
        ),
        cmd!(query "xref.formats", "Cross-Reference Formats", [], None, "{} → [{name, definition}]", has_doc, |s, _| {
            Ok(serde_json::to_value(&s.doc()?.doc.xref_formats).unwrap_or_default())
        }),
        cmd!(
            "xref.defineFormat",
            "Define Cross-Reference Format…",
            ["Type", "Hyperlinks & Cross-References"],
            None,
            "{name, definition} — building blocks: <fullPara />, <paraText />, <paraNum />, <pageNum />, <txtAnchrName />, <chapNum />, <fileName />, <partialPara delim=\":\" includeDelim=\"false\" />; creates or replaces",
            has_doc,
            define_format
        ),
        cmd!("xref.setFormat", "Set Cross-Reference Format", [], None, "{story, index, format}", has_doc, set_format),
    ]
}

fn in_story_text(s: &Session) -> std::result::Result<(), String> {
    super::has_text(s)?;
    match s.active().and_then(|d| d.selection.text) {
        Some(t) if t.cell.is_some() => Err("cross-references go in story text (not table cells or footnotes yet)".into()),
        _ => Ok(()),
    }
}

/// The destination anchor from params, creating a paragraph anchor when needed.
fn destination(d: &mut designcraft_doc::Document, p: &Value) -> Result<u64> {
    if let Some(a) = p.get("anchor").and_then(Value::as_u64) {
        return d.find_anchor(a).map(|_| a).ok_or_else(|| bad("xref.insert", format!("no anchor {a}")));
    }
    let (sid, pos) = if let Some(text) = str_param(p, "paragraph") {
        let hit = d.stories.values().find_map(|st| st.text.find(text).map(|i| (st.id, i)));
        hit.ok_or_else(|| bad("xref.insert", format!("no paragraph contains `{text}`")))?
    } else if let (Some(sid), Some(pi)) = (p.get("story").and_then(Value::as_u64), p.get("para").and_then(Value::as_u64)) {
        let st = d.story(StoryId(sid)).ok_or_else(|| bad("xref.insert", "no such story"))?;
        let r = st.para_ranges().get(pi as usize).cloned().ok_or_else(|| bad("xref.insert", "no such paragraph"))?;
        (StoryId(sid), r.start)
    } else {
        return Err(bad("xref.insert", "give `anchor`, `paragraph` or `story` + `para`"));
    };
    let before = d.story(sid).map_or(0, |st| st.len());
    let id = d.paragraph_anchor(sid, pos).ok_or_else(|| bad("xref.insert", "could not anchor the paragraph"))?;
    let grew = d.story(sid).map_or(0, |st| st.len()).saturating_sub(before);
    if grew > 0
        && let Some((asid, apos)) = d.find_anchor(id)
    {
        d.adjust_text_ranges(asid, apos..apos, grew);
    }
    Ok(id)
}

fn insert(s: &mut Session, p: &Value) -> Result<Value> {
    let p = p.clone();
    s.edit(|d, sel| {
        let format = str_param(&p, "format").unwrap_or("Full Paragraph & Page Number").to_string();
        if d.xref_format(&format).is_none() {
            return Err(bad("xref.insert", format!("no cross-reference format `{format}`")));
        }
        let t = sel.text.ok_or_else(|| bad("xref.insert", "no insertion point"))?;
        // A new paragraph anchor before the caret in the same story shifts the caret.
        let len0 = d.story(t.story).map_or(0, |st| st.len());
        let target = destination(d, &p)?;
        let mut t2 = t;
        if let Some((asid, apos)) = d.find_anchor(target)
            && asid == t.story
            && apos <= t.range().start
        {
            let grew = d.story(t.story).map_or(0, |st| st.len()) - len0;
            t2.anchor += grew;
            t2.focus += grew;
        }
        let st = d.story_mut(t.story).ok_or(designcraft_doc::DocError::NoStory(t.story))?;
        let r = t2.range();
        let r = r.start.min(st.len())..r.end.min(st.len());
        st.delete(r.clone());
        st.insert_xref(r.start, CrossRef { target, format, ..Default::default() });
        if t.cell.is_none() {
            d.adjust_text_ranges(t.story, r.clone(), designcraft_doc::XREF_MARK.len_utf8());
        }
        let pos = r.start + designcraft_doc::XREF_MARK.len_utf8();
        sel.text = Some(TextSel { anchor: pos, focus: pos, ..t2 });
        Ok(json!({"target": target, "pos": r.start}))
    })
}

fn create_anchor(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("anchor.create", "missing name"))?.to_string();
    if name.trim().is_empty() {
        return Err(bad("anchor.create", "a text anchor needs a name (a cross-reference and a hyperlink find it by that name)"));
    }
    // Two anchors of the same name made every reference to it ambiguous: `xref.insert` and
    // `hyperlink.create` take the first they find, and a file writes both under one name.
    if s.doc()?.doc.stories.values().any(|st| st.anchors.iter().any(|a| a.name == name)) {
        return Err(bad("anchor.create", format!("a text anchor named `{name}` is already in this document (anchor.list names them)")));
    }
    s.edit(|d, sel| {
        let t = sel.text.ok_or_else(|| bad("anchor.create", "no insertion point"))?;
        let st = d.story_mut(t.story).ok_or(designcraft_doc::DocError::NoStory(t.story))?;
        let at = t.range().start.min(st.len());
        let id = st.insert_anchor(at, &name);
        if t.cell.is_none() {
            d.adjust_text_ranges(t.story, at..at, designcraft_doc::ANCHOR_MARK.len_utf8());
        }
        let pos = t.focus + designcraft_doc::ANCHOR_MARK.len_utf8();
        sel.text = Some(TextSel { anchor: pos, focus: pos, ..t });
        Ok(json!({"id": id}))
    })
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let d = s.doc()?.doc.clone();
    let index = s.cache.xref_index(&d);
    let mut out = Vec::new();
    for st in d.stories.values() {
        for ((pos, _), x) in st.text.match_indices(designcraft_doc::XREF_MARK).zip(&st.xrefs) {
            let text = designcraft_compose::xref::xref_text(&d, x, Some(&index));
            out.push(json!({"story": st.id.0, "pos": pos, "target": x.target, "format": x.format, "text": text}));
        }
    }
    Ok(Value::Array(out))
}

fn list_anchors(s: &mut Session, p: &Value) -> Result<Value> {
    let (d, index) = match str_param(p, "path") {
        // Another file (a Go To Destination in another document): read through the automation read roots, and
        // laid out on a cache of its own, so the session's caches stay this session's documents'.
        Some(path) => {
            // A stored Go To Destination path comes from the document: one naming a network share would make
            // the app contact that host.
            if !designcraft_doc::is_safe_file_path(path) {
                return Err(bad("anchor.list", "`path` must be a relative path or a local absolute path"));
            }
            let bytes = crate::io::read_file(path).map_err(crate::EngineError::Other)?;
            let mut d = super::from_bytes(&bytes)?;
            // Composed as an open document is, with the session's user dictionaries: their
            // hyphenation exceptions move text, and with it the pages anchors land on.
            d.dictionaries = s.user_dictionaries().clone();
            let d = std::sync::Arc::new(d);
            let index = designcraft_compose::Cache::new().xref_index(&d);
            (d, index)
        }
        None => {
            let d = s.doc()?.doc.clone();
            let index = s.cache.xref_index(&d);
            (d, index)
        }
    };
    let mut out = Vec::new();
    for st in d.stories.values() {
        for a in &st.anchors {
            out.push(json!({"id": a.id, "name": a.name, "story": st.id.0, "pos": st.anchor_pos(a.id), "page": index.page(a.id)}));
        }
    }
    Ok(Value::Array(out))
}

fn define_format(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("xref.defineFormat", "missing name"))?.to_string();
    let definition = str_param(p, "definition").ok_or_else(|| bad("xref.defineFormat", "missing definition"))?.to_string();
    s.edit(|d, _| {
        match d.xref_formats.iter_mut().find(|f| f.name == name) {
            Some(f) => f.definition = definition.clone(),
            None => d.xref_formats.push(XrefFormat { name: name.clone(), definition: definition.clone() }),
        }
        Ok(Value::Null)
    })
}

fn set_format(s: &mut Session, p: &Value) -> Result<Value> {
    let sid = p.get("story").and_then(Value::as_u64).map(StoryId).ok_or_else(|| bad("xref.setFormat", "missing story"))?;
    let k = p.get("index").and_then(Value::as_u64).ok_or_else(|| bad("xref.setFormat", "missing index"))? as usize;
    let format = str_param(p, "format").ok_or_else(|| bad("xref.setFormat", "missing format"))?.to_string();
    s.edit(|d, _| {
        if d.xref_format(&format).is_none() {
            return Err(bad("xref.setFormat", format!("no cross-reference format `{format}`")));
        }
        let st = d.story_mut(sid).ok_or(designcraft_doc::DocError::NoStory(sid))?;
        let x = st.xrefs.get_mut(k).ok_or_else(|| bad("xref.setFormat", "no such cross-reference"))?;
        let x = std::sync::Arc::make_mut(x);
        x.format = format;
        // A new format generates the text again, replacing any edits (InDesign does the same).
        x.text = None;
        st.rev = st.rev.wrapping_add(1);
        Ok(Value::Null)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_reference_follows_its_destination() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
        // A heading on page 3 and a referring frame on page 1.
        let sp = s.doc().unwrap().doc.page_loc(2).unwrap().0;
        let r = s
            .execute("frame.create", &json!({"spread": sp, "rect": [72, 72, 400, 200], "content": "text", "text": "Results: what we found"}))
            .unwrap();
        let head = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "See ."})).unwrap();
        let src = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        s.execute("text.select", &json!({"story": src.0, "anchor": 4, "focus": 4})).unwrap();
        s.execute("xref.insert", &json!({"paragraph": "Results"})).unwrap();
        let l = s.execute("xref.list", &json!({})).unwrap();
        assert_eq!(l[0]["text"], "\u{201C}Results: what we found\u{201D} on page 3");
        // Edit the heading: the reference follows without an update step.
        // The paragraph now starts with its (zero-width) anchor mark.
        let at = designcraft_doc::ANCHOR_MARK.len_utf8();
        s.execute("text.select", &json!({"story": head.0, "anchor": at, "focus": at})).unwrap();
        s.execute("text.insert", &json!({"text": "Key "})).unwrap();
        let l = s.execute("xref.list", &json!({})).unwrap();
        assert_eq!(l[0]["text"], "\u{201C}Key Results: what we found\u{201D} on page 3");
        // Formats.
        s.execute("xref.setFormat", &json!({"story": src.0, "index": 0, "format": "Partial Paragraph"})).unwrap();
        assert_eq!(s.execute("xref.list", &json!({})).unwrap()[0]["text"], "\u{201C}Key Results\u{201D}");
        s.execute("xref.defineFormat", &json!({"name": "Short", "definition": "(p. <pageNum />)"})).unwrap();
        s.execute("xref.setFormat", &json!({"story": src.0, "index": 0, "format": "Short"})).unwrap();
        assert_eq!(s.execute("xref.list", &json!({})).unwrap()[0]["text"], "(p. 3)");
        // The generated text is composed into the source frame.
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, src, None);
        let glyphs: usize = cs.frames[0].lines.iter().map(|l| l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).count()).sum();
        assert!(glyphs >= "See (p. 3).".replace(' ', "").len(), "{glyphs}");
        // Deleting the destination paragraph's anchor leaves an unresolved reference.
        let a = s.execute("anchor.list", &json!({})).unwrap();
        assert_eq!(a[0]["page"], "3");
        s.execute("text.select", &json!({"story": head.0, "anchor": 0, "focus": 3})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        assert_eq!(s.execute("xref.list", &json!({})).unwrap()[0]["text"], "??");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.execute("xref.list", &json!({})).unwrap()[0]["text"], "(p. 3)");
    }

    /// A story with cross-references was composed again after every edit anywhere in the document
    /// (its cache key held the whole document's signature): on a long document every trial edit
    /// cost seconds. It is composed again only when what its references show changes.
    #[test]
    fn a_cross_reference_source_is_composed_again_only_when_what_it_shows_changes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
        let sp = s.doc().unwrap().doc.page_loc(2).unwrap().0;
        let head = s.execute("frame.create", &json!({"spread": sp, "rect": [72, 72, 400, 200], "content": "text", "text": "Results"})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "See ."})).unwrap();
        let src = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": src.0, "anchor": 4, "focus": 4})).unwrap();
        s.execute("xref.insert", &json!({"paragraph": "Results"})).unwrap();
        s.execute("xref.defineFormat", &json!({"name": "Short", "definition": "(p. <pageNum />)"})).unwrap();
        s.execute("xref.setFormat", &json!({"story": src.0, "index": 0, "format": "Short"})).unwrap();
        let composed = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            s.cache.get(d, src, None)
        };
        let before = composed(&s);
        // An unrelated frame elsewhere changes: the source's composition stays.
        let other = s.execute("frame.create", &json!({"spread": sp, "rect": [72, 400, 400, 500], "content": "text", "text": "Other"})).unwrap();
        s.execute("selection.set", &json!({"ids": [other["id"]]})).unwrap();
        s.execute("transform.move", &json!({"dx": 0, "dy": 10})).unwrap();
        assert!(std::sync::Arc::ptr_eq(&before, &composed(&s)), "composed again after an unrelated edit");
        // The destination's page gets another number: the reference follows.
        s.execute("edit.deselectAll", &json!({})).unwrap();
        s.edit(|d, _| {
            d.sections[0].start_number = Some(10);
            Ok(())
        })
        .unwrap();
        assert_eq!(s.execute("xref.list", &json!({})).unwrap()[0]["text"], "(p. 12)");
        let after = composed(&s);
        assert!(!std::sync::Arc::ptr_eq(&before, &after), "kept a composition showing the old page");
        let glyphs = |c: &designcraft_compose::ComposedStory| c.frames[0].lines.iter().map(|l| l.glyphs.len()).sum::<usize>();
        assert!(glyphs(&after) > glyphs(&before), "the composition shows the longer page number");
        // The destination's text changes: composed again.
        s.execute("xref.setFormat", &json!({"story": src.0, "index": 0, "format": "Full Paragraph"})).unwrap();
        let now = composed(&s);
        s.execute("text.select", &json!({"story": head["story"], "anchor": 3, "focus": 3})).unwrap();
        s.execute("text.insert", &json!({"text": "x"})).unwrap();
        assert!(!std::sync::Arc::ptr_eq(&now, &composed(&s)), "kept a composition showing the old destination text");
    }

    /// The cross-reference index takes anchor pages from compositions made without an index, which
    /// the cache keeps. Such a composition still shows its destinations' text, so one kept from
    /// before the destination grew left an anchor behind the reference on its old page.
    #[test]
    fn an_anchor_behind_a_cross_reference_moves_with_the_destination_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
        let page = |s: &Session, i: usize| s.doc().unwrap().doc.page_loc(i).unwrap().0;
        let head =
            s.execute("frame.create", &json!({"spread": page(&s, 2), "rect": [72, 72, 400, 200], "content": "text", "text": "Results"})).unwrap();
        // The source holds one line on page 1 and goes on in a frame on page 2.
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 372, 92], "content": "text", "text": "See . End"})).unwrap();
        let src = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("text.thread", &json!({"from": r["id"], "rect": [72, 72, 372, 200], "spread": page(&s, 1)})).unwrap();
        s.execute("text.select", &json!({"story": src.0, "anchor": 4, "focus": 4})).unwrap();
        s.execute("xref.insert", &json!({"paragraph": "Results"})).unwrap();
        let end = s.doc().unwrap().doc.story(src).unwrap().text.len();
        s.execute("text.select", &json!({"story": src.0, "anchor": end, "focus": end})).unwrap();
        s.execute("anchor.create", &json!({"name": "End"})).unwrap();
        let end_page = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            let id = d.story(src).unwrap().anchors.iter().find(|a| a.name == "End").unwrap().id;
            s.cache.xref_index(d).page_index(id).unwrap()
        };
        let before = end_page(&s);
        let at = s.doc().unwrap().doc.story(designcraft_doc::StoryId(head["story"].as_u64().unwrap())).unwrap().text.len();
        s.execute("text.select", &json!({"story": head["story"], "anchor": at, "focus": at})).unwrap();
        s.execute("text.insert", &json!({"text": " of everything that was measured in the long study of last year"})).unwrap();
        assert!(end_page(&s) > before, "the anchor kept the page it had before the reference grew");
    }

    /// Two text anchors of the same name made every reference to it ambiguous: `xref.insert
    /// {"anchor": "A"}` and `hyperlink.create {"anchor": "A"}` take the first they find, and an
    /// exported file writes both destinations under one name.
    #[test]
    fn a_text_anchor_name_is_the_documents_so_it_is_not_reused() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Photo one here"})).unwrap();
        let select = |s: &mut Session, story: serde_json::Value, from: usize| {
            s.execute("text.select", &json!({"story": story, "anchor": from, "focus": from})).unwrap();
        };
        select(&mut s, a["story"].clone(), 0);
        s.execute("anchor.create", &json!({"name": "Photo 1"})).unwrap();

        // The same name again, in the same story and in another one.
        select(&mut s, a["story"].clone(), 10);
        let e = s.execute("anchor.create", &json!({"name": "Photo 1"})).expect_err("refused").to_string();
        assert!(e.contains("already in this document"), "{e}");
        let sp = s.doc().unwrap().doc.page_loc(1).unwrap().0;
        let b = s.execute("frame.create", &json!({"spread": sp, "rect": [72, 72, 400, 200], "content": "text", "text": "Photo two"})).unwrap();
        select(&mut s, b["story"].clone(), 0);
        assert!(s.execute("anchor.create", &json!({"name": "Photo 1"})).is_err(), "not in another story either");
        // A name of spaces is not a name.
        assert!(s.execute("anchor.create", &json!({"name": "   "})).is_err());
        assert!(s.execute("anchor.create", &json!({"name": ""})).is_err());

        // One anchor, so a reference by name can only mean that one.
        let anchors = s.execute("anchor.list", &json!({})).unwrap();
        assert_eq!(anchors.as_array().unwrap().len(), 1, "{anchors}");
        // Another name is fine.
        s.execute("anchor.create", &json!({"name": "Photo 2"})).unwrap();
        assert_eq!(s.execute("anchor.list", &json!({})).unwrap().as_array().unwrap().len(), 2);
        // The check is on the name, not on where it is: a name that differs only in case is a
        // different name, as it is everywhere else in the document.
        select(&mut s, b["story"].clone(), 0);
        s.execute("anchor.create", &json!({"name": "photo 1"})).expect("a different name");
    }

    #[test]
    fn cross_reference_into_a_story_with_a_running_header_composes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let head = s.execute("frame.create", &json!({"rect": [72, 72, 400, 120], "content": "text", "text": "Chapter"})).unwrap()["story"].clone();
        let body = s.execute("frame.create", &json!({"rect": [72, 200, 400, 300], "content": "text", "text": "See"})).unwrap()["story"].clone();
        s.execute("text.select", &json!({"story": head, "anchor": 0, "focus": 0})).unwrap();
        s.execute("variables.insert", &json!({"name": "Running Header"})).unwrap();
        s.execute("text.select", &json!({"story": body, "anchor": 3, "focus": 3})).unwrap();
        s.execute("xref.insert", &json!({"story": head, "para": 0})).unwrap();
        // The cross-reference index and the running-header index used to build each other without end.
        assert_eq!(s.execute("xref.list", &json!({})).unwrap()[0]["text"], "\u{201C}Chapter\u{201D} on page 1");
        // The header shows the body's paragraph in front of its own text.
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, StoryId(head.as_u64().unwrap()), None);
        let glyphs: usize = cs.frames[0].lines.iter().map(|l| l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).count()).sum();
        assert_eq!(glyphs, "SeeChapter".len());
    }

    /// The anchor's page was measured with the running header left empty, so a long header in
    /// front of it, which pushes it onto the next page as shown, left the reference on the old page.
    #[test]
    fn cross_reference_page_follows_a_running_header_that_moves_its_destination() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        // The heading the running header shows, on page 1.
        let heading = "Alpha beta gamma delta epsilon zeta eta theta iota kappa";
        let head = s.execute("frame.create", &json!({"rect": [72, 36, 500, 60], "content": "text", "text": heading})).unwrap()["story"].clone();
        // A one-line frame on page 1 threaded to one on page 2: the header (which does not break
        // across lines), then the destination in the same paragraph.
        let a = s.execute("frame.create", &json!({"rect": [72, 200, 272, 218], "content": "text", "text": " Target"})).unwrap();
        let sp = s.doc().unwrap().doc.page_loc(1).unwrap().0;
        let b = s.execute("frame.create", &json!({"spread": sp, "rect": [72, 200, 272, 400], "content": "text"})).unwrap();
        s.execute("text.thread", &json!({"from": a["id"], "to": b["id"]})).unwrap();
        let dest = a["story"].clone();
        s.execute("text.select", &json!({"story": dest, "anchor": 0, "focus": 0})).unwrap();
        s.execute("variables.insert", &json!({"name": "Running Header"})).unwrap();
        let at = s.doc().unwrap().doc.story(StoryId(dest.as_u64().unwrap())).unwrap().text.find("Target").unwrap();
        s.execute("text.select", &json!({"story": dest, "anchor": at, "focus": at})).unwrap();
        let anchor = s.execute("anchor.create", &json!({"name": "Target"})).unwrap()["id"].clone();
        // The reference, on page 2.
        let r = s.execute("frame.create", &json!({"spread": sp, "rect": [300, 200, 500, 300], "content": "text", "text": "See"})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 3, "focus": 3})).unwrap();
        s.execute("xref.insert", &json!({"anchor": anchor, "format": "Page Number"})).unwrap();

        // The page the destination is shown on, and the one the reference gives, with the
        // session's cache and with a fresh one.
        let sid = StoryId(dest.as_u64().unwrap());
        let pages = |s: &mut Session| {
            let d = s.doc().unwrap().doc.clone();
            let st = d.story(sid).unwrap();
            let (id, pos) = (st.anchors[0].id, st.anchor_pos(st.anchors[0].id).unwrap());
            let shown = designcraft_compose::vars::page_of(&d, &s.cache.get(&d, sid, None), pos).unwrap();
            let fresh = designcraft_compose::Cache::new();
            let fresh = designcraft_compose::xref::XrefIndex::build(&d, &|story| fresh.get(&d, story, None)).page_index(id);
            (shown, s.execute("xref.list", &json!({})).unwrap()[0]["text"].clone(), fresh)
        };
        // The long header pushes the destination onto page 2.
        assert_eq!(pages(&mut s), (1, json!("page 2"), Some(1)));
        // A short heading brings it back.
        let len = s.doc().unwrap().doc.story(StoryId(head.as_u64().unwrap())).unwrap().len();
        s.execute("text.select", &json!({"story": head, "anchor": 0, "focus": len})).unwrap();
        s.execute("text.insert", &json!({"text": "Hi"})).unwrap();
        assert_eq!(pages(&mut s), (0, json!("page 1"), Some(0)));
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(pages(&mut s), (1, json!("page 2"), Some(1)));
    }

    /// Every `/Rect` in an exported PDF, as `[x0, y0, x1, y1]`: the link annotations of a
    /// document with nothing else annotated.
    fn link_rects(s: &mut Session) -> Vec<[f64; 4]> {
        let r = s.execute("file.exportPdf", &json!({})).unwrap();
        let bytes = super::super::file::base64_decode(r["base64"].as_str().unwrap());
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let mut out = Vec::new();
        for part in text.split("/Rect[").skip(1) {
            let Some(end) = part.find(']') else { continue };
            let v: Vec<f64> = part[..end].split_whitespace().filter_map(|n| n.parse().ok()).collect();
            if let [x0, y0, x1, y1] = v[..] {
                out.push([x0, y0, x1, y1]);
            }
        }
        out
    }

    /// A cross-reference's link covered its first letter only: the source range is the one marker
    /// character, and the glyphs of the text it generates all point at that character while only
    /// the first of them owns it, so measuring the glyphs that own their bytes measured one glyph
    /// — a ~7 pt link under ~40 pt of text (#1446).
    #[test]
    fn a_cross_references_link_covers_the_text_it_generated() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let sp = s.doc().unwrap().doc.page_loc(1).unwrap().0;
        s.execute("frame.create", &json!({"spread": sp, "rect": [72, 72, 400, 200], "content": "text", "text": "Photo 1"})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "See  for details."})).unwrap();
        let src = r["story"].clone();
        s.execute("text.select", &json!({"story": src, "anchor": 4, "focus": 4})).unwrap();
        s.execute("xref.defineFormat", &json!({"name": "Bare", "definition": "<paraText />"})).unwrap();
        s.execute("xref.insert", &json!({"paragraph": "Photo 1", "format": "Bare"})).unwrap();
        let generated = s.execute("xref.list", &json!({})).unwrap()[0]["text"].as_str().unwrap().to_string();
        assert_eq!(generated, "Photo 1");
        let xref_rects = link_rects(&mut s);
        assert_eq!(xref_rects.len(), 1, "one link, for the cross-reference: {xref_rects:?}");
        let xref_width = xref_rects[0][2] - xref_rects[0][0];

        // The same text, written out and linked as text: the same letters in the same font at the
        // same size, so the two links cover the same width.
        let mut t = Session::new();
        t.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let r = t
            .execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": format!("See {generated} for details.")}))
            .unwrap();
        let story = r["story"].clone();
        let (start, end) = (4, 4 + generated.len());
        t.execute("text.select", &json!({"story": story, "anchor": start, "focus": end})).unwrap();
        t.execute("hyperlink.create", &json!({"page": 2})).unwrap();
        let plain = link_rects(&mut t);
        assert_eq!(plain.len(), 1, "{plain:?}");
        let plain_width = plain[0][2] - plain[0][0];

        assert!(plain_width > 20.0, "the text is wider than one glyph: {plain_width}");
        assert!((xref_width - plain_width).abs() < 1.0, "the cross-reference covers its text: {xref_width} vs {plain_width}");
        // And it starts where the text starts.
        assert!((xref_rects[0][0] - plain[0][0]).abs() < 1.0, "{:?} vs {:?}", xref_rects[0], plain[0]);
    }

    /// A link starting at the first character of a numbered paragraph took the number in: the
    /// composer gives the list label that character's offset and no length, so the rectangle
    /// reached over text outside the link (noted in review of #1446).
    #[test]
    fn a_links_rectangle_leaves_out_the_number_a_list_adds() {
        // The same linked words twice: once in a plain paragraph, once in a numbered one.
        let width = |numbered: bool| {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
            let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Linked words here"})).unwrap();
            let story = r["story"].clone();
            if numbered {
                s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
                s.execute("type.para", &json!({"attrs": {"listType": "numbers"}})).unwrap();
            }
            // The link starts at the paragraph's first character, where the label also sits.
            s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": "Linked words".len()})).unwrap();
            s.execute("hyperlink.create", &json!({"page": 2})).unwrap();
            let rects = link_rects(&mut s);
            assert_eq!(rects.len(), 1, "one link (numbered: {numbered}): {rects:?}");
            (rects[0][2] - rects[0][0], rects[0][0])
        };

        let (plain, plain_x0) = width(false);
        let (listed, listed_x0) = width(true);
        assert!(plain > 20.0, "the linked words are wider than one glyph: {plain}");
        // The same letters at the same size, so the link is the same width either way. The label
        // sits before the text and the paragraph is indented for it, so the rectangle starts
        // further right -- but it covers the words and nothing else.
        assert!((listed - plain).abs() < 1.0, "the number is not inside the link: {listed} vs {plain}");
        assert!(listed_x0 >= plain_x0, "the numbered paragraph's text starts no earlier: {listed_x0} vs {plain_x0}");
    }

    /// A list label's tab can carry a leader: the paragraph defines a stop at the Tab Position
    /// with one, so the composer does not add its own stop there and the label's tab takes that
    /// leader. Those leader glyphs carry the paragraph's first byte, as the label does, but were
    /// not flagged as part of it -- so a link starting at the first text character swept them into
    /// its rectangle and it reached back across the label (#1495 review).
    #[test]
    fn a_links_rectangle_leaves_out_the_leader_of_a_list_labels_tab() {
        let left_edge = |leader: bool| {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
            let r = s.execute("frame.create", &json!({"rect": [72, 72, 460, 200], "content": "text", "text": "Chapter one here"})).unwrap();
            let story = r["story"].clone();
            s.execute("text.select", &json!({"story": story.clone(), "anchor": 0, "focus": 1})).unwrap();
            s.execute("type.para", &json!({"listType": "numbers", "listTab": 72})).unwrap();
            if leader {
                s.execute("type.tabs.add", &json!({"position": 72, "leader": "."})).unwrap();
            }
            s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": "Chapter one".len()})).unwrap();
            s.execute("hyperlink.create", &json!({"page": 2})).unwrap();
            let rects = link_rects(&mut s);
            assert_eq!(rects.len(), 1, "one link (leader: {leader}): {rects:?}");
            rects[0][0]
        };

        // The same link, with and without a leader on the label's tab: the leader sits between the
        // label and the text, so taking it in would move the rectangle's left edge leftwards.
        let plain = left_edge(false);
        let dotted = left_edge(true);
        assert!((dotted - plain).abs() < 0.5, "the leader is left out of the link: {dotted} vs {plain}");
    }

    /// The rectangle is the extent of the selected glyphs, not the first and the last of them.
    /// Kenten marks and ruby are appended after a line's base glyphs, so with only the first
    /// character marked the last glyph in the range was that mark, sitting over the first
    /// character -- and the link ended there, leaving the rest of it unclickable (noted in
    /// review of #1446).
    #[test]
    fn a_links_rectangle_spans_its_glyphs_whatever_order_they_are_in() {
        let width = |marked: bool| {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
            let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Linked words here"})).unwrap();
            let story = r["story"].clone();
            if marked {
                // The first character only, so its mark is the line's last glyph.
                s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 1})).unwrap();
                s.execute("type.char", &json!({"attrs": {"kenten": true}})).unwrap();
            }
            s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": "Linked words".len()})).unwrap();
            s.execute("hyperlink.create", &json!({"page": 2})).unwrap();
            let rects = link_rects(&mut s);
            assert_eq!(rects.len(), 1, "one link (marked: {marked}): {rects:?}");
            rects[0][2] - rects[0][0]
        };

        let plain = width(false);
        assert!(plain > 20.0, "the linked words are wider than one glyph: {plain}");
        // A mark over the first character does not shorten the link to that character.
        let marked = width(true);
        assert!((marked - plain).abs() < 1.0, "the link still covers its words: {marked} vs {plain}");
    }
}
