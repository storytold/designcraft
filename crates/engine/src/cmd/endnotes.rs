//! Type › Insert Endnote and Document Endnote Options. Endnote text lives with its reference;
//! the endnote frame (made on a new last page with the first endnote) lists them all.

use designcraft_doc::{ParaFormat, SpreadRef, StoryId};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, has_text, ok};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "endnote.insert",
            "Insert Endnote",
            ["Type"],
            None,
            "{text?} — a reference at the insertion point; the first one makes the endnote frame on a new last page → {story, id, frame}",
            has_text,
            insert
        ),
        cmd!("endnote.edit", "Edit Endnote", [], None, "{story, id, text}", has_doc, |s, p| {
            let (sid, id) = target(p)?;
            let text = super::text_param(p, "text");
            s.edit(|d, _| {
                let style = d.endnote_options.para_style.clone();
                let st = d.story_mut(sid).ok_or_else(|| bad("endnote.edit", "no such story"))?;
                let n = st.endnote_mut(id).ok_or_else(|| bad("endnote.edit", format!("no endnote {id}")))?;
                n.text = designcraft_doc::Story::with_text(StoryId(0), &text, ParaFormat { style, ..Default::default() });
                ok()
            })
        }),
        cmd!("endnote.delete", "Delete Endnote", [], None, "{story, id} — removes the reference and its text", has_doc, |s, p| {
            let (sid, id) = target(p)?;
            s.edit(|d, sel| {
                let st = d.story_mut(sid).ok_or_else(|| bad("endnote.delete", "no such story"))?;
                let k = st.endnotes.iter().position(|n| n.id == id).ok_or_else(|| bad("endnote.delete", format!("no endnote {id}")))?;
                let at = st
                    .text
                    .match_indices(designcraft_doc::ENDNOTE_REF)
                    .nth(k)
                    .map(|(i, _)| i)
                    .ok_or_else(|| bad("endnote.delete", format!("endnote {id} has no reference in the text")))?;
                let len = designcraft_doc::ENDNOTE_REF.len_utf8();
                super::notes::follow_delete(sel, sid, at..at + len);
                st.delete(at..at + len);
                d.adjust_text_ranges(sid, at..at + len, 0);
                ok()
            })
        }),
        cmd!(query "endnote.list", "Endnotes", [], None, "{} → [{story, id, number, text}] in numbering order", has_doc, |s, _| {
            let d = &s.doc()?.doc;
            let mut out = Vec::new();
            let starts = d.number_starts();
            for st in d.stories.values().filter(|st| !st.endnotes.is_empty()) {
                let first = starts.endnote(st.id);
                for (k, n) in st.endnotes.iter().enumerate() {
                    out.push(json!({"story": st.id.0, "id": n.id, "number": first.saturating_add(k as u32), "text": n.text.text}));
                }
            }
            out.sort_by_key(|v| v["number"].as_u64());
            Ok(Value::Array(out))
        }),
        cmd!(
            "endnote.options",
            "Document Endnote Options…",
            ["Type"],
            None,
            "{style?: arabic|upperRoman|lowerRoman|upperLetters|lowerLetters|kanji, startAt?, prefix?, suffix?, heading?, headingStyle?, paraStyle?, separator?} → the options",
            has_doc,
            |s, p| {
                let cur = serde_json::to_value(&s.doc()?.doc.endnote_options).map_err(|e| bad("endnote.options", e.to_string()))?;
                let mut new = cur.clone();
                if let (Some(n), Some(o)) = (new.as_object_mut(), p.as_object()) {
                    for (k, v) in o {
                        if !n.contains_key(k) {
                            return Err(bad("endnote.options", format!("unknown option {k}")));
                        }
                        n.insert(k.clone(), v.clone());
                    }
                }
                let opts: designcraft_doc::EndnoteOptions = serde_json::from_value(new.clone()).map_err(|e| bad("endnote.options", e.to_string()))?;
                if new != cur {
                    s.edit(|d, _| {
                        // Endnotes in the old paragraph style take the new one; one with a style of its own keeps it.
                        let (was, now) = (d.endnote_options.para_style.clone(), opts.para_style.clone());
                        if was != now {
                            restyle_endnotes(d, &was, &now);
                        }
                        d.endnote_options = opts;
                        ok()
                    })?;
                }
                Ok(new)
            }
        ),
    ]
}

fn target(p: &Value) -> Result<(StoryId, u64)> {
    let sid = p.get("story").and_then(Value::as_u64).ok_or_else(|| bad("endnote", "`story` required"))?;
    let id = p.get("id").and_then(Value::as_u64).ok_or_else(|| bad("endnote", "`id` required"))?;
    Ok((StoryId(sid), id))
}

fn insert(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "endnote.insert";
    let st = s.doc()?;
    let ts = st.selection.text.ok_or_else(|| bad(ID, "place the insertion point in text"))?;
    if ts.cell.is_some() {
        return Err(bad(ID, "endnotes go in story text, not tables or footnotes"));
    }
    if st.doc.endnote_story == Some(ts.story) {
        return Err(bad(ID, "the endnote frame lists the endnotes"));
    }
    let text = super::text_param(p, "text");
    let at = ts.anchor.max(ts.focus);
    s.edit(|d, sel| {
        // The endnote frame: a text frame in the margins of a new last page.
        let mut frame = None;
        if d.endnote_story.is_none() {
            let last = d.page_count().saturating_sub(1);
            let parent = d.page_loc(last).and_then(|(si, pi)| d.spreads[si].pages[pi].parent);
            let new = d.insert_pages(Some(last), 1, parent)?;
            let at = d.page_positions(&new).first().and_then(|page| d.page_loc(*page));
            let (si, pi) = at.ok_or_else(|| bad(ID, "page insert failed"))?;
            let r = d.spreads[si].pages[pi].margin_rect();
            let layer = d.default_layer();
            let (fid, esid) = d.add_text_frame(SpreadRef::Doc(si), r, layer, "", ParaFormat::default())?;
            d.endnote_story = Some(esid);
            frame = Some(fid.0);
        }
        let style = d.endnote_options.para_style.clone();
        let story = d.story_mut(ts.story).ok_or_else(|| bad(ID, "no such story"))?;
        let id = story
            .insert_endnote(at, &text, ParaFormat { style, ..Default::default() })
            .ok_or_else(|| bad(ID, "the story's endnotes don't match its references"))?;
        d.adjust_text_ranges(ts.story, at..at, designcraft_doc::ENDNOTE_REF.len_utf8());
        let caret = at + designcraft_doc::ENDNOTE_REF.len_utf8();
        if let Some(t) = &mut sel.text {
            (t.anchor, t.focus) = (caret, caret);
        }
        Ok(json!({"story": ts.story.0, "id": id, "frame": frame}))
    })
}

/// Every endnote paragraph in the paragraph style `was` takes `now`.
fn restyle_endnotes(d: &mut designcraft_doc::Document, was: &str, now: &str) {
    let ids: Vec<StoryId> = d.stories.keys().copied().collect();
    for sid in ids {
        let Some(st) = d.stories.get(&sid).filter(|st| st.endnotes.iter().any(|n| n.text.paras.iter().any(|p| p.style == was))) else { continue };
        let notes: Vec<u64> = st.endnotes.iter().map(|n| n.id).collect();
        let Some(st) = d.story_mut(sid) else { continue };
        for id in notes {
            if let Some(n) = st.endnote_mut(id) {
                for p in n.text.paras.iter_mut().filter(|p| p.style == was) {
                    p.style = now.to_string();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn endnotes_number_through_the_document_and_fill_the_endnote_frame() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha beta."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let r1 = s.execute("endnote.insert", &json!({"text": "First source."})).unwrap();
        let pages = s.doc().unwrap().doc.page_count();
        assert_eq!(pages, 3, "a new last page holds the endnote frame");
        assert!(r1["frame"].is_u64());
        s.execute("text.select", &json!({"story": a["story"], "anchor": 0, "focus": 0})).unwrap();
        let r0 = s.execute("endnote.insert", &json!({"text": "Earlier."})).unwrap();
        assert!(r0["frame"].is_null(), "one endnote frame");
        let list = s.execute("endnote.list", &json!({})).unwrap();
        assert_eq!(list.as_array().unwrap().len(), 2);
        let d = s.doc().unwrap().doc.clone();
        let esid = d.endnote_story.unwrap();
        assert_eq!(d.stories[&esid].text, "Endnotes\n1\tEarlier.\n2\tFirst source.", "numbered in text order");
        // The references are numbered in the composed text.
        let sid = designcraft_doc::StoryId(a["story"].as_u64().unwrap());
        let cs = s.cache.get(&d, sid, None);
        let shown = cs.frames[0].lines[0].glyphs.len();
        assert!(shown > "Alpha beta.".chars().count(), "reference numbers take glyphs");
        s.execute("endnote.edit", &json!({"story": r1["story"], "id": r1["id"], "text": "Edited."})).unwrap();
        s.execute("endnote.options", &json!({"style": "lowerRoman", "heading": "Notes"})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.stories[&esid].text, "Notes\ni\tEarlier.\nii\tEdited.");
        s.execute("endnote.delete", &json!({"story": r0["story"], "id": r0["id"]})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.stories[&esid].text, "Notes\ni\tEdited.");
        assert_eq!(d.stories[&sid].text.matches(designcraft_doc::ENDNOTE_REF).count(), 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.stories[&esid].text, "Notes\ni\tEarlier.\nii\tEdited.");
    }

    /// Italics and character styles applied to endnote text in the endnote frame stay there
    /// through later edits (#1398).
    #[test]
    fn formatting_applied_in_the_endnote_frame_is_kept() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha beta."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "See Moby-Dick, passim."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("endnote.insert", &json!({"text": "Earlier."})).unwrap();
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        let text = s.doc().unwrap().doc.stories[&esid].text.clone();
        let at = |w: &str| text.find(w).unwrap();
        let (moby, passim) = (at("Moby-Dick"), at("passim"));
        s.execute("text.select", &json!({"story": esid.0, "anchor": moby, "focus": moby + "Moby-Dick".len()})).unwrap();
        s.execute("type.char", &json!({"attrs": {"fontStyle": "Italic"}})).unwrap();
        s.execute("style.character.create", &json!({"name": "Foreign", "chars": {"fontStyle": "Italic"}})).unwrap();
        s.execute("text.select", &json!({"story": esid.0, "anchor": passim, "focus": passim + "passim".len()})).unwrap();
        s.execute("style.character.apply", &json!({"name": "Foreign"})).unwrap();
        // Another edit rebuilds the endnote frame.
        s.execute("endnote.options", &json!({"heading": "Notes"})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let note = &d.stories[&sid].endnote(r["id"].as_u64().unwrap()).unwrap().text;
        let style_of = |f: &designcraft_doc::CharFormat| serde_json::to_value(&f.over).unwrap()["fontStyle"].clone();
        assert_eq!(style_of(note.char_format_of(4)), json!("Italic"), "direct italic kept in the endnote");
        assert_eq!(style_of(note.char_format_of(0)), serde_json::Value::Null, "the rest stays roman");
        assert_eq!(note.char_format_of(15).style, "Foreign", "character style kept in the endnote");
        let shown = &d.stories[&esid];
        assert_ne!(shown.text, text, "the new heading rebuilt the frame");
        assert_eq!(style_of(shown.char_format_of(shown.text.find("Moby").unwrap())), json!("Italic"));
        assert_eq!(shown.char_format_of(shown.text.find("passim").unwrap()).style, "Foreign");
        assert_eq!(style_of(shown.char_format_of(shown.text.find("Earlier").unwrap())), serde_json::Value::Null);
        // Undo takes the character style back off.
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let note = &d.stories[&sid].endnote(r["id"].as_u64().unwrap()).unwrap().text;
        assert_ne!(note.char_format_of(15).style, "Foreign");
    }

    /// A paragraph style applied in the endnote frame does not strip the endnotes' own italics.
    #[test]
    fn paragraph_style_applied_in_the_endnote_frame_keeps_the_endnote_formatting() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha beta."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "See Moby-Dick."})).unwrap();
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        let text = s.doc().unwrap().doc.stories[&esid].text.clone();
        let moby = text.find("Moby-Dick").unwrap();
        s.execute("text.select", &json!({"story": esid.0, "anchor": moby, "focus": moby + "Moby-Dick".len()})).unwrap();
        s.execute("type.char", &json!({"attrs": {"fontStyle": "Italic"}})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Quote", "chars": {"fontStyle": "Italic"}})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Quote"})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let note = &d.stories[&sid].endnote(r["id"].as_u64().unwrap()).unwrap().text;
        let style_of = |f: &designcraft_doc::CharFormat| serde_json::to_value(&f.over).unwrap()["fontStyle"].clone();
        assert_eq!(style_of(note.char_format_of(4)), json!("Italic"), "the endnote keeps its italic");
    }

    #[test]
    fn deleting_an_endnote_keeps_the_caret_on_its_character() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha beta."})).unwrap();
        let sid = designcraft_doc::StoryId(a["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "Source."})).unwrap();
        let n = designcraft_doc::ENDNOTE_REF.len_utf8();
        // "beta" is selected after the reference.
        s.execute("text.select", &json!({"story": a["story"], "anchor": 6 + n, "focus": 10 + n})).unwrap();
        s.execute("endnote.delete", &json!({"story": r["story"], "id": r["id"]})).unwrap();
        let t = s.doc().unwrap().selection.text.unwrap();
        assert_eq!((t.anchor, t.focus), (6, 10));
        assert_eq!(&s.doc().unwrap().doc.stories[&sid].text[t.anchor..t.focus], "beta");
    }

    /// Changing Endnote Options' paragraph style restyles the endnotes that had it; one with a style of its own (one
    /// read from a file) keeps it.
    /// A cross-reference's format set in the endnote frame stays set: the change goes into its endnote, so the frame,
    /// rebuilt from the endnotes, doesn't put the old format back.
    #[test]
    fn a_cross_reference_format_set_in_the_endnote_frame_stays_set() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Results\nSee"})).unwrap();
        let sid = designcraft_doc::StoryId(a["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 11, "focus": 11})).unwrap();
        let id = s.execute("endnote.insert", &json!({"text": "See "})).unwrap()["id"].as_u64().unwrap();
        s.edit(|d, _| {
            let target = d.paragraph_anchor(sid, 0).unwrap();
            for (name, definition) in [("Page", "page <pageNum />"), ("Name", "<paraText />")] {
                d.xref_formats.push(designcraft_doc::XrefFormat { name: name.into(), definition: definition.into() });
            }
            let note = &mut d.story_mut(sid).unwrap().endnote_mut(id).unwrap().text;
            note.insert_xref(4, designcraft_doc::CrossRef { target, format: "Page".into(), text: None, page: None });
            Ok(())
        })
        .unwrap();
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        assert_eq!(s.doc().unwrap().doc.stories[&esid].xrefs.len(), 1, "the frame shows the endnote's cross-reference");
        s.execute("xref.setFormat", &json!({"story": esid.0, "index": 0, "format": "Name"})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.stories[&esid].xrefs[0].format, "Name", "the frame keeps the new format");
        assert_eq!(d.stories[&sid].endnote(id).unwrap().text.xrefs[0].format, "Name", "and so does the endnote");
    }

    #[test]
    fn endnote_options_paragraph_style_restyles_the_endnotes_that_had_it() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha beta."})).unwrap();
        let mut ids = Vec::new();
        for at in [5, 10] {
            s.execute("text.select", &json!({"story": a["story"], "anchor": at, "focus": at})).unwrap();
            let r = s.execute("endnote.insert", &json!({"text": "Note."})).unwrap();
            ids.push(r["id"].as_u64().unwrap());
        }
        let sid = designcraft_doc::StoryId(a["story"].as_u64().unwrap());
        let old = s.doc().unwrap().doc.endnote_options.para_style.clone();
        s.edit(|d, _| {
            let n = d.story_mut(sid).unwrap().endnote_mut(ids[1]).unwrap();
            n.text.paras[0].style = "Own".into();
            Ok(())
        })
        .unwrap();
        s.execute("endnote.options", &json!({"paraStyle": "Notes Big"})).unwrap();
        let style = |s: &Session, id: u64| s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.paras[0].style.clone();
        assert_ne!(old, "Notes Big");
        assert_eq!(style(&s, ids[0]), "Notes Big", "the endnote in the old style follows");
        assert_eq!(style(&s, ids[1]), "Own", "the endnote with a style of its own keeps it");
    }
}
