//! Type › Insert Endnote and Document Endnote Options. Endnote text lives with its reference;
//! the endnote frame (made on a new last page with the first endnote) lists them all.

use designcraft_doc::{ParaFormat, SpreadRef, StoryId, TextSel};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, has_text, ok};
use crate::{Result, Session};

/// The endnote whose text in the endnote frame holds the caret: (its story, its id). A caret at either end of an
/// endnote's text is in it, so one that has just typed the last character still is.
fn caret_endnote(s: &Session) -> Option<(StoryId, u64)> {
    let st = s.active()?;
    let t = st.selection.text?;
    if t.cell.is_some() || st.doc.endnote_story != Some(t.story) {
        return None;
    }
    st.doc.endnote_frame_spans().into_iter().find(|(_, _, r)| r.start <= t.focus && t.focus <= r.end).map(|(owner, id, _)| (owner, id))
}

fn in_endnote(s: &Session) -> std::result::Result<(), String> {
    has_text(s)?;
    caret_endnote(s).map(|_| ()).ok_or_else(|| "the insertion point is not in endnote text".into())
}

/// Type › Go to Endnote Reference: the caret goes from the endnote's text to just after its reference.
fn go_to_reference(s: &mut Session, _: &Value) -> Result<Value> {
    const ID: &str = "endnote.goToReference";
    let (owner, id) = caret_endnote(s).ok_or_else(|| bad(ID, "the insertion point is not in endnote text"))?;
    let st = s.doc_mut()?;
    if st.selection.text.is_none() {
        return Err(bad(ID, "no caret"));
    }
    let story = st.doc.story(owner).ok_or_else(|| bad(ID, "no such story"))?;
    let k = story.endnotes.iter().position(|n| n.id == id).ok_or_else(|| bad(ID, format!("no endnote {id}")))?;
    let at = story
        .text
        .match_indices(designcraft_doc::ENDNOTE_REF)
        .nth(k)
        .map(|(i, _)| i)
        .ok_or_else(|| bad(ID, format!("endnote {id} has no reference in the text")))?;
    let pos = at + designcraft_doc::ENDNOTE_REF.len_utf8();
    // The caret leaves the endnote frame: Select Frame and switching tools then take the body story's frame.
    st.selection.text = Some(TextSel { story: owner, anchor: pos, focus: pos, frame: None, cell: None });
    st.bump_revision();
    s.typing_format = None;
    Ok(json!({"story": owner.0, "pos": pos}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "endnote.insert",
            "Insert Endnote",
            ["Type"],
            None,
            "{text?} — a reference at the insertion point; the first one makes the endnote frame on a new last page → {story, id, frame}",
            can_insert,
            insert
        ),
        cmd!(
            noundo "endnote.goToReference",
            "Go to Endnote Reference",
            ["Type"],
            None,
            "{} — from endnote text in the endnote frame, puts the caret after the endnote's reference",
            in_endnote,
            go_to_reference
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

/// Insert Endnote is offered where it can put a reference: in story text, not a table cell or the endnote frame
/// (where Insert Endnote itself leaves the caret).
fn can_insert(s: &Session) -> std::result::Result<(), String> {
    has_text(s)?;
    let st = s.doc().map_err(|e| e.to_string())?;
    match st.selection.text {
        Some(ts) if ts.cell.is_some() => Err("endnotes go in story text, not tables or footnotes".into()),
        Some(ts) if st.doc.endnote_story == Some(ts.story) => Err("the endnote frame lists the endnotes".into()),
        _ => Ok(()),
    }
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
    let mut out = s.edit(|d, sel| {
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
        // The caret goes to the end of the new endnote's text in the endnote frame, as the frame will show it once this
        // edit has generated it again; without a frame to show it, after the reference.
        let caret = at + designcraft_doc::ENDNOTE_REF.len_utf8();
        sel.text = match (d.endnote_story, d.endnote_frame_span(ts.story, id)) {
            (Some(esid), Some(r)) => Some(TextSel { story: esid, anchor: r.end, focus: r.end, frame: None, cell: None }),
            _ => Some(TextSel { anchor: caret, focus: caret, ..ts }),
        };
        Ok(json!({"story": ts.story.0, "id": id, "frame": frame}))
    })?;
    // Where the endnote frame has no room for the new endnote's end, no line shows a caret there: it stays after the
    // new reference, and the result says the endnote is overset.
    let st = s.doc()?;
    let (doc, sel) = (st.doc.clone(), st.selection.text);
    if let Some(t) = sel.filter(|t| Some(t.story) == doc.endnote_story)
        && crate::compose::caret(&s.cache.get(&doc, t.story, None), t.focus).is_none()
    {
        let caret = at + designcraft_doc::ENDNOTE_REF.len_utf8();
        s.doc_mut()?.selection.text = Some(TextSel { anchor: caret, focus: caret, ..ts });
        out["overset"] = json!(true);
        out["warning"] = json!(OVERSET);
    }
    Ok(out)
}

/// Insert Endnote's warning when the endnote frame has no room to show the new endnote.
pub const OVERSET: &str = "The new endnote is overset: the endnote frame has no room to show it";

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;
    use designcraft_doc::StoryId;
    use designcraft_doc::TextSel;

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

    /// Insert Endnote puts the caret at the end of the new endnote's text in the endnote frame, and what is typed,
    /// deleted or pasted there goes into the endnote, so the frame, generated again from the endnotes, keeps it (#3525).
    /// An endnote of two paragraphs shows as one line, and an edit after its return lands after it. Edits to the
    /// generated number, separator and heading, and text holding marks an endnote can't hold, are dropped. Undo takes
    /// typing back out of the endnote.
    #[test]
    fn text_typed_in_the_endnote_frame_goes_into_the_endnote() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha beta."})).unwrap();
        let body = a["story"].as_u64().unwrap();
        s.execute("text.select", &json!({"story": body, "anchor": 5, "focus": 5})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "First"})).unwrap();
        let (sid, id) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        let note = |s: &Session| s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text.clone();
        let shown = |s: &Session| s.doc().unwrap().doc.stories[&esid].text.clone();
        let sel = s.doc().unwrap().selection.text.unwrap();
        assert_eq!((sel.story, sel.anchor, sel.focus), (esid, shown(&s).len(), shown(&s).len()), "the caret ends the new endnote");
        // Typed at the caret.
        s.execute("text.insert", &json!({"text": " source"})).unwrap();
        assert_eq!((note(&s).as_str(), shown(&s).as_str()), ("First source", "Endnotes\n1\tFirst source"));
        // Replaced and deleted inside it.
        let at = shown(&s).find("First").unwrap();
        s.execute("text.select", &json!({"story": esid.0, "anchor": at, "focus": at + "First".len()})).unwrap();
        s.execute("text.insert", &json!({"text": "Main"})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        assert_eq!(note(&s), "Mai source");
        // Typed into the number or the heading: dropped by the frame's rebuild, the endnote unchanged.
        for at in [shown(&s).find('1').unwrap(), 2] {
            s.execute("text.select", &json!({"story": esid.0, "anchor": at, "focus": at})).unwrap();
            s.execute("text.insert", &json!({"text": "X"})).unwrap();
            assert_eq!((note(&s).as_str(), shown(&s).as_str()), ("Mai source", "Endnotes\n1\tMai source"));
        }
        // An endnote holding a footnote reference or an anchored object isn't made by typing.
        let end = shown(&s).len();
        s.execute("text.select", &json!({"story": esid.0, "anchor": end, "focus": end})).unwrap();
        s.execute("text.insert", &json!({"text": format!("x{}", designcraft_doc::FOOTNOTE_REF)})).unwrap();
        assert_eq!(note(&s), "Mai source");
        // Two paragraphs show as one line; typed after the return, the text goes after it.
        s.execute("endnote.edit", &json!({"story": sid.0, "id": id, "text": "One\nTwo"})).unwrap();
        assert_eq!(shown(&s), "Endnotes\n1\tOne Two");
        let at = shown(&s).find("Two").unwrap();
        s.execute("text.select", &json!({"story": esid.0, "anchor": at, "focus": at})).unwrap();
        s.execute("text.insert", &json!({"text": "and "})).unwrap();
        assert_eq!((note(&s).as_str(), shown(&s).as_str()), ("One\nand Two", "Endnotes\n1\tOne and Two"));
        // Undo takes it back out.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!((note(&s).as_str(), shown(&s).as_str()), ("One\nTwo", "Endnotes\n1\tOne Two"));
        // A second endnote goes in from the body again.
        s.execute("text.select", &json!({"story": body, "anchor": 0, "focus": 0})).unwrap();
        s.execute("endnote.insert", &json!({"text": "Earlier"})).unwrap();
        s.execute("text.insert", &json!({"text": "!"})).unwrap();
        assert_eq!(shown(&s), "Endnotes\n1\tEarlier!\n2\tOne Two");
    }

    /// After Go to Endnote Reference from a caret placed in the endnote frame by a click (which records that frame), Select
    /// Frame selects the body text's frame, not the endnote frame.
    #[test]
    fn go_to_endnote_reference_leaves_the_endnote_frame() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha beta."})).unwrap();
        let (body, body_frame) = (StoryId(a["story"].as_u64().unwrap()), a["id"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": body.0, "anchor": 5, "focus": 5})).unwrap();
        s.execute("endnote.insert", &json!({"text": "Note."})).unwrap();
        let d = &s.doc().unwrap().doc;
        let esid = d.endnote_story.unwrap();
        let note_frame = d.stories[&esid].frames[0];
        let at = d.stories[&esid].text.find("Note.").unwrap() + 2;
        s.doc_mut().unwrap().selection.text = Some(TextSel { story: esid, anchor: at, focus: at, frame: Some(note_frame), cell: None });
        s.execute("endnote.goToReference", &json!({})).unwrap();
        s.execute("text.exitToFrame", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().selection.items.iter().map(|i| i.0).collect::<Vec<_>>(), vec![body_frame]);
    }

    /// Go to Endnote Reference: from an endnote's text in the endnote frame, the caret goes to just after that
    /// endnote's reference in the body text; elsewhere it does not apply.
    #[test]
    fn go_to_endnote_reference_returns_to_just_after_the_reference() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha beta gamma."})).unwrap();
        let body = StoryId(a["story"].as_u64().unwrap());
        // Two endnotes; Insert Endnote puts the caret in the new endnote's text, where the user types it.
        for at in [5, 11] {
            s.execute("text.select", &json!({"story": body.0, "anchor": at, "focus": at})).unwrap();
            s.execute("endnote.insert", &json!({})).unwrap();
            s.execute("text.insert", &json!({"text": format!("Note at {at}.")})).unwrap();
        }
        let caret = |s: &Session| s.doc().unwrap().selection.text.map(|t| (t.story, t.focus, t.cell.is_none())).unwrap();
        let refs: Vec<usize> = s.doc().unwrap().doc.stories[&body].text.match_indices(designcraft_doc::ENDNOTE_REF).map(|(i, _)| i).collect();
        let after = |k: usize| refs[k] + designcraft_doc::ENDNOTE_REF.len_utf8();
        s.execute("endnote.goToReference", &json!({})).unwrap();
        assert_eq!(caret(&s), (body, after(1), true), "back after the second endnote's reference, in the body text");
        // From the first endnote's text, in the frame: back after the first reference.
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        let shown = s.doc().unwrap().doc.stories[&esid].text.clone();
        let first = shown.find("Note at 5.").unwrap() + 2;
        s.execute("text.select", &json!({"story": esid.0, "anchor": first, "focus": first})).unwrap();
        s.execute("endnote.goToReference", &json!({})).unwrap();
        assert_eq!(caret(&s), (body, after(0), true));
        // In the body text it does not apply, and the caret stays.
        assert!(s.execute("endnote.goToReference", &json!({})).is_err());
        assert_eq!(caret(&s), (body, after(0), true));
    }

    /// Where the endnote frame's text repeats, comparing it before and after an edit can't tell where the edit was; the
    /// caret can. Deleting the generated "1\t" before an endnote that starts with "1\t" leaves the endnote alone, and
    /// deleting the endnote's own "1\t" takes it out of the endnote. With Track Changes on, typing over endnote text in
    /// the frame marks the old text deleted in the endnote too, so Accept All leaves only the new text.
    #[test]
    fn endnote_frame_edits_go_where_they_were_made() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha beta."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "1\tText"})).unwrap();
        let (sid, id) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        let note = |s: &Session| s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text.clone();
        let shown = |s: &Session| s.doc().unwrap().doc.stories[&esid].text.clone();
        let delete = |s: &mut Session, at: usize, len: usize| {
            s.execute("text.select", &json!({"story": esid.0, "anchor": at, "focus": at + len})).unwrap();
            s.execute("text.delete", &json!({})).unwrap();
        };
        let numbered = shown(&s);
        let own = numbered.rfind("1\tText").unwrap();
        assert!(numbered[..own].ends_with("1\t"), "the generated number comes right before: {numbered:?}");
        // The generated number: dropped by the rebuild, the endnote unchanged.
        delete(&mut s, own - 2, 2);
        assert_eq!((note(&s).as_str(), shown(&s)), ("1\tText", numbered.clone()));
        // The endnote's own "1\t": out of the endnote.
        delete(&mut s, own, 2);
        assert_eq!(note(&s), "Text");
        // Typed over with Track Changes on: the replaced text is marked deleted in the endnote, not kept.
        s.execute("changes.track", &json!({"on": true})).unwrap();
        let at = shown(&s).rfind("Text").unwrap();
        s.execute("text.select", &json!({"story": esid.0, "anchor": at, "focus": at + "Text".len()})).unwrap();
        s.execute("text.insert", &json!({"text": "Note"})).unwrap();
        s.execute("changes.acceptAll", &json!({})).unwrap();
        assert_eq!(note(&s), "Note");
        assert!(shown(&s).ends_with("\tNote"), "{:?}", shown(&s));

        // The same for an endnote that starts with the separator, and for a space right before a return (which the
        // frame shows as a space too): the deletion lands where it was made.
        for (text, gone_at, after) in [("\tfoo", None, "\tfoo"), ("One \nTwo", Some("One "), "One\nTwo")] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 1})).unwrap();
            let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha."})).unwrap();
            s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
            let r = s.execute("endnote.insert", &json!({"text": text})).unwrap();
            let (sid, id) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
            let esid = s.doc().unwrap().doc.endnote_story.unwrap();
            let shown = s.doc().unwrap().doc.stories[&esid].text.clone();
            let entry = shown.rfind(&text.replace('\n', " ")).unwrap();
            // Without `gone_at`, the generated separator just before the entry; otherwise the endnote's own space.
            let at = gone_at.map_or(entry - 1, |p| entry + p.len() - 1);
            s.execute("text.select", &json!({"story": esid.0, "anchor": at, "focus": at + 1})).unwrap();
            s.execute("text.delete", &json!({})).unwrap();
            assert_eq!(s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text, after, "{text:?} in {shown:?}");
        }
    }

    /// Changes typed into two endnotes with Track Changes on are kept in the endnotes, and Accept All (or Reject All)
    /// resolves both, not only one.
    #[test]
    fn accept_and_reject_all_resolve_every_endnote() {
        for accept in [true, false] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 1})).unwrap();
            let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha beta."})).unwrap();
            let mut notes = vec![];
            for (at, text) in [(5, "cat"), (10, "sun")] {
                s.execute("text.select", &json!({"story": a["story"], "anchor": at, "focus": at})).unwrap();
                let r = s.execute("endnote.insert", &json!({"text": text})).unwrap();
                notes.push((StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap()));
            }
            let esid = s.doc().unwrap().doc.endnote_story.unwrap();
            let shown = |s: &Session| s.doc().unwrap().doc.stories[&esid].text.clone();
            s.execute("changes.track", &json!({"on": true})).unwrap();
            for (old, new) in [("cat", "dog"), ("sun", "sky")] {
                let at = shown(&s).find(old).unwrap();
                s.execute("text.select", &json!({"story": esid.0, "anchor": at, "focus": at + old.len()})).unwrap();
                s.execute("text.insert", &json!({"text": new})).unwrap();
            }
            s.execute(if accept { "changes.acceptAll" } else { "changes.rejectAll" }, &json!({})).unwrap();
            let texts: Vec<String> =
                notes.iter().map(|(sid, id)| s.doc().unwrap().doc.stories[sid].endnote(*id).unwrap().text.text.clone()).collect();
            let want = if accept { ["dog", "sky"] } else { ["cat", "sun"] };
            assert_eq!(texts, want, "accept {accept}");
            for w in want {
                assert!(shown(&s).contains(w), "accept {accept}: {:?}", shown(&s));
            }
        }
    }

    /// Find/Change in the endnote frame leaves its text selected, so no caret says where an edit was. In "One \nTwo",
    /// shown as "One  Two", a match over both spaces takes in the return the frame can't show: the change is refused, so
    /// the endnote keeps its return and nothing is reported changed that the frame's rebuild would undo.
    #[test]
    fn find_change_in_the_endnote_frame_keeps_an_endnotes_returns() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "One \nTwo"})).unwrap();
        let (sid, id) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        assert!(s.doc().unwrap().doc.stories[&esid].text.contains("One  Two"));
        let out = s.execute("find.change", &json!({"find": "One  ", "change": "One ", "scope": "story", "story": esid.0}));
        assert!(out.is_err(), "refused, not reported as changed: {out:?}");
        let note = s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text.clone();
        assert!(note.contains('\n'), "the endnote lost its return: {note:?}");
        assert_eq!(note, "One \nTwo", "the endnote unchanged");
    }

    /// Find/Change in the endnote frame that changes text on both sides of an endnote's return changes each match where it
    /// is and keeps the return between them (the frame shows it as a space): the unchanged text between the matches
    /// comes from the endnote, not the frame.
    #[test]
    fn find_change_across_an_endnotes_return_keeps_the_return() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "cat\ncat"})).unwrap();
        let (sid, id) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        s.execute("find.change", &json!({"find": "cat", "change": "dog", "scope": "story", "story": esid.0})).unwrap();
        let note = s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text.clone();
        assert_eq!(note, "dog\ndog");
    }

    /// Find/Change formatting its replacements across an endnote's return formats the whole of each replacement in the
    /// endnote, letters it keeps from the old text as well, and the return stays.
    #[test]
    fn find_change_formatting_across_an_endnotes_return_covers_whole_words() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "cat\ncat"})).unwrap();
        let (sid, id) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        let p = json!({"find": "cat", "change": "cot", "attrs": {"fontStyle": "Italic"}, "scope": "story", "story": esid.0});
        s.execute("find.change", &p).unwrap();
        let doc = &s.doc().unwrap().doc;
        let note = &doc.stories[&sid].endnote(id).unwrap().text;
        assert_eq!(note.text, "cot\ncot");
        for (i, c) in note.text.char_indices().filter(|(_, c)| *c != '\n') {
            assert_eq!(note.format_after(i).over.font_style.as_deref(), Some("Italic"), "{c:?} at {i}");
        }
    }

    /// Find/Change in the endnote frame changes each match where it was found: in "a\na", changing every "a" to a space
    /// gives " \n ", the return between the two, though the frame shows all three as spaces.
    #[test]
    fn find_change_in_the_endnote_frame_changes_each_match_where_it_was() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "a\na"})).unwrap();
        let (sid, id) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        s.execute("find.change", &json!({"find": "a", "change": " ", "scope": "story", "story": esid.0})).unwrap();
        assert_eq!(s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text, " \n ");
    }

    /// Find/Change's count is what the endnote took: in a long endnote with a return between two matches, both
    /// replacements reach the endnote, the return stays, and the count says two.
    #[test]
    fn find_change_in_a_long_endnote_counts_what_it_changed() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let long = "x".repeat(2100);
        let r = s.execute("endnote.insert", &json!({"text": format!("cat{long}\ncat")})).unwrap();
        let (sid, id) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        let out = s.execute("find.change", &json!({"find": "cat", "change": "dog", "scope": "story", "story": esid.0})).unwrap();
        let note = s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text.clone();
        assert_eq!(note, format!("dog{long}\ndog"));
        assert_eq!(out["count"], 2);
    }

    /// When Accept All takes out a body reference, its endnote goes from the frame, and the numbers after it can change
    /// length: a caret in a later endnote's text stays in that endnote, where it was in it, so what is typed next goes
    /// there.
    #[test]
    fn accept_all_keeps_a_frame_caret_in_its_endnote() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let text = "a b c d e f g h i j k.";
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": text})).unwrap();
        let body = StoryId(a["story"].as_u64().unwrap());
        // Eleven endnotes, so taking out the first renumbers "10" to "9" and "11" to "10" as well.
        let mut notes = vec![];
        for k in (0..11).rev() {
            s.execute("text.select", &json!({"story": body.0, "anchor": 2 * k + 1, "focus": 2 * k + 1})).unwrap();
            let r = s.execute("endnote.insert", &json!({"text": format!("note{k}")})).unwrap();
            notes.push(r["id"].as_u64().unwrap());
        }
        notes.reverse();
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        s.execute("changes.track", &json!({"on": true})).unwrap();
        // Delete the first reference with Track Changes on: it stays, marked deleted, until accepted.
        let first = s.doc().unwrap().doc.stories[&body].text.find(designcraft_doc::ENDNOTE_REF).unwrap();
        s.execute("text.select", &json!({"story": body.0, "anchor": first, "focus": first + designcraft_doc::ENDNOTE_REF.len_utf8()})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        // The caret in the last endnote's text, after "note".
        let at = s.doc().unwrap().doc.stories[&esid].text.find("note10").unwrap() + 4;
        s.execute("text.select", &json!({"story": esid.0, "anchor": at, "focus": at})).unwrap();
        s.execute("changes.acceptAll", &json!({})).unwrap();
        s.execute("changes.track", &json!({"on": false})).unwrap();
        s.execute("text.insert", &json!({"text": "X", "raw": true})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert!(d.stories[&body].endnote(notes[0]).is_none(), "the first endnote went with its reference");
        assert_eq!(d.stories[&body].endnote(notes[10]).unwrap().text.text, "noteX10", "typed where the caret was");
        for (k, id) in notes.iter().enumerate().skip(1).take(9) {
            assert_eq!(d.stories[&body].endnote(*id).unwrap().text.text, format!("note{k}"), "endnote {k} is unchanged");
        }
    }

    /// Accept or Reject All counts each endnote change once (the endnote frame only shows it), and a caret in the
    /// endnote frame moves past endnote text it takes out, also when only the endnotes' story is resolved.
    #[test]
    fn endnote_changes_resolve_once_and_keep_the_frame_caret() {
        let session = || {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 1})).unwrap();
            let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha beta."})).unwrap();
            let mut notes = vec![];
            for (at, text) in [(5, "Z"), (10, "tail")] {
                s.execute("text.select", &json!({"story": a["story"], "anchor": at, "focus": at})).unwrap();
                let r = s.execute("endnote.insert", &json!({"text": text})).unwrap();
                notes.push((StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap()));
            }
            let esid = s.doc().unwrap().doc.endnote_story.unwrap();
            s.execute("changes.track", &json!({"on": true})).unwrap();
            let at = s.doc().unwrap().doc.stories[&esid].text.rfind('Z').unwrap();
            s.execute("text.select", &json!({"story": esid.0, "anchor": at, "focus": at})).unwrap();
            s.execute("text.insert", &json!({"text": "abc"})).unwrap();
            s.execute("changes.track", &json!({"on": false})).unwrap();
            (s, notes, esid)
        };
        let note = |s: &Session, (sid, id): (StoryId, u64)| s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text.clone();
        // One insertion, one change.
        let (mut s, notes, _) = session();
        assert_eq!(note(&s, notes[0]), "abcZ");
        let r = s.execute("changes.acceptAll", &json!({})).unwrap();
        assert_eq!((r["changes"].as_u64(), note(&s, notes[0]).as_str()), (Some(1), "abcZ"));
        // Rejected from the endnotes' story with the caret before "tail": typing lands there.
        let (mut s, notes, esid) = session();
        let at = s.doc().unwrap().doc.stories[&esid].text.rfind("tail").unwrap();
        s.execute("text.select", &json!({"story": esid.0, "anchor": at, "focus": at})).unwrap();
        s.execute("changes.rejectAll", &json!({"story": notes[0].0.0})).unwrap();
        assert_eq!(note(&s, notes[0]), "Z");
        s.execute("text.insert", &json!({"text": "X"})).unwrap();
        assert_eq!((note(&s, notes[0]).as_str(), note(&s, notes[1]).as_str()), ("Z", "Xtail"));
    }

    /// A body text "ab" with an endnote after each letter, both endnotes "cat".
    fn two_cat_endnotes() -> (Session, StoryId, [u64; 2], StoryId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "ab"})).unwrap();
        let body = StoryId(a["story"].as_u64().unwrap());
        let mut ids = [0; 2];
        for (k, at) in [(1, 2), (0, 1)] {
            s.execute("text.select", &json!({"story": body.0, "anchor": at, "focus": at})).unwrap();
            ids[k] = s.execute("endnote.insert", &json!({"text": "cat"})).unwrap()["id"].as_u64().unwrap();
        }
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        (s, body, ids, esid)
    }

    /// A document-wide Change All that takes out a body reference (its endnote with it) and changes text in another
    /// endnote changes that endnote too: the edit in the endnote that went is not counted, the one in the endnote that
    /// stays is kept and counted.
    #[test]
    fn change_all_that_removes_a_reference_keeps_edits_to_the_other_endnotes() {
        let (mut s, body, [first, second], _) = two_cat_endnotes();
        let find = format!("a{}|cat", designcraft_doc::ENDNOTE_REF);
        let out = s.execute("find.change", &json!({"find": find, "grep": true, "change": ""})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert!(d.stories[&body].endnote(first).is_none(), "the first reference went, and its endnote");
        let kept = d.stories[&body].endnote(second).unwrap().text.text.clone();
        assert!(!kept.contains("cat"), "the other endnote's match changed: {kept:?}");
        assert_eq!(out["count"], 2, "the body match and the endnote that stays");
    }

    /// Find/Change counts only replacements the endnote frame keeps: a match in the generated heading is put back by the
    /// frame's rebuild, so it isn't counted, and Change on it alone changes nothing.
    #[test]
    fn find_change_counts_only_what_the_endnote_frame_keeps() {
        let (mut s, body, [first, second], esid) = two_cat_endnotes();
        s.execute("endnote.options", &json!({"heading": "cat"})).unwrap();
        let out = s.execute("find.change", &json!({"find": "cat", "change": "dog", "scope": "story", "story": esid.0})).unwrap();
        let d = &s.doc().unwrap().doc;
        for id in [first, second] {
            assert_eq!(d.stories[&body].endnote(id).unwrap().text.text, "dog");
        }
        assert!(d.stories[&esid].text.starts_with("cat\n"), "the heading is generated");
        assert_eq!(out["count"], 2, "the two endnotes, not the heading");
        // Change on the heading alone.
        s.execute("text.select", &json!({"story": esid.0, "anchor": 0, "focus": 3})).unwrap();
        let out = s.execute("find.change", &json!({"find": "cat", "change": "dog", "found": true, "scope": "story", "story": esid.0})).unwrap();
        assert_eq!(out["count"], 0, "{out}");
    }

    /// One endnote "cat" in body text "ab", in a frame whose heading is `heading`.
    fn one_cat_endnote(heading: &str) -> (Session, StoryId, u64, StoryId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "ab"})).unwrap();
        let body = StoryId(a["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": body.0, "anchor": 1, "focus": 1})).unwrap();
        let id = s.execute("endnote.insert", &json!({"text": "cat"})).unwrap()["id"].as_u64().unwrap();
        s.execute("endnote.options", &json!({"heading": heading})).unwrap();
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        (s, body, id, esid)
    }

    /// A format-only Change All in the endnote frame counts only formatting an endnote keeps: the generated heading's
    /// formatting goes with the frame's rebuild.
    #[test]
    fn format_only_change_all_counts_only_formatting_the_endnotes_keep() {
        let italic = json!({"find": "cat", "attrs": {"fontStyle": "Italic"}, "scope": "story"});
        let style = |s: &Session, body: StoryId, id: u64| {
            s.doc().unwrap().doc.stories[&body].endnote(id).unwrap().text.runs().map(|(_, f)| f.over.font_style.clone()).collect::<Vec<_>>()
        };
        // The heading alone.
        let (mut s, body, id, esid) = one_cat_endnote("cat");
        s.execute("endnote.edit", &json!({"story": body.0, "id": id, "text": "dog"})).unwrap();
        let mut p = italic.clone();
        p["story"] = json!(esid.0);
        let out = s.execute("find.change", &p).unwrap();
        assert_eq!(out["count"], 0, "{out}");
        assert_eq!(style(&s, body, id), [None], "the endnote untouched");
        // The heading and the endnote.
        let (mut s, body, id, esid) = one_cat_endnote("cat");
        p["story"] = json!(esid.0);
        let out = s.execute("find.change", &p).unwrap();
        assert_eq!(out["count"], 1, "the endnote, not the heading: {out}");
        assert_eq!(style(&s, body, id), [Some("Italic".to_owned())]);
    }

    /// Change with `first` in the endnote frame changes the first match an endnote keeps: a match in the generated heading
    /// before it doesn't end the search having changed nothing.
    #[test]
    fn change_first_in_the_endnote_frame_goes_past_the_heading() {
        for grep in [false, true] {
            let (mut s, body, id, esid) = one_cat_endnote("cat");
            let p = json!({"find": "cat", "change": "dog", "first": true, "grep": grep, "scope": "story", "story": esid.0});
            let out = s.execute("find.change", &p).unwrap();
            assert_eq!(out["count"], 1, "grep {grep}: {out}");
            assert_eq!(s.doc().unwrap().doc.stories[&body].endnote(id).unwrap().text.text, "dog", "grep {grep}");
        }
    }

    /// Change on the found text in the endnote frame changes it only where an endnote keeps it: on the generated heading,
    /// or with a paragraph style (each endnote keeps its own paragraphs), it changes nothing, counts 0, and leaves the
    /// selection and Find Next where they were.
    #[test]
    fn change_on_the_found_text_in_the_endnote_frame_counts_only_what_is_kept() {
        let font_style = |s: &Session, at: usize| {
            s.doc().unwrap().doc.stories[&s.doc().unwrap().doc.endnote_story.unwrap()].char_format_at(at).over.font_style.clone()
        };
        let change = |s: &mut Session, esid: StoryId, at: usize, extra: serde_json::Value| {
            s.execute("text.select", &json!({"story": esid.0, "anchor": at, "focus": at + 3})).unwrap();
            let mut p = json!({"find": "cat", "found": true, "scope": "story", "story": esid.0});
            p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let out = s.execute("find.change", &p).unwrap();
            let t = s.doc().unwrap().selection.text.unwrap();
            (out["count"].clone(), t.range())
        };
        let italic = json!({"attrs": {"fontStyle": "Italic"}});
        // The generated heading.
        let (mut s, body, id, esid) = one_cat_endnote("cat");
        assert_eq!(change(&mut s, esid, 0, italic.clone()), (json!(0), 0..3), "the heading: nothing, selection kept");
        assert_eq!(font_style(&s, 1), None, "the heading is as generated");
        // The endnote's own text.
        let at = s.doc().unwrap().doc.endnote_frame_span(body, id).unwrap().start;
        assert_eq!(change(&mut s, esid, at, italic).0, json!(1));
        let note = &s.doc().unwrap().doc.stories[&body].endnote(id).unwrap().text;
        assert_eq!(note.char_format_at(1).over.font_style.as_deref(), Some("Italic"), "kept in the endnote");
        assert_eq!(font_style(&s, at + 1).as_deref(), Some("Italic"), "and shown in the frame");
        // A paragraph style on the endnote's text.
        s.execute("style.paragraph.create", &json!({"name": "Loud"})).unwrap();
        let (count, selected) = change(&mut s, esid, at, json!({"paraStyle": "Loud"}));
        assert_eq!((count, selected), (json!(0), at..at + 3), "not kept: nothing");
        let note = &s.doc().unwrap().doc.stories[&body].endnote(id).unwrap().text;
        assert_ne!(note.paras[0].style, "Loud");
    }

    /// All Documents Change with `first` goes on past a document whose only match is generated endnote-frame text, to
    /// the first match a change is kept in.
    #[test]
    fn all_documents_change_first_goes_past_a_generated_endnote_heading() {
        let (mut s, body, id, _) = one_cat_endnote("cat");
        s.execute("endnote.edit", &json!({"story": body.0, "id": id, "text": "dog"})).unwrap();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let b = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "one cat"})).unwrap();
        s.execute("file.activate", &json!({"index": 0})).unwrap();
        let out = s.execute("find.change", &json!({"find": "cat", "change": "cow", "scope": "allDocuments", "first": true})).unwrap();
        assert_eq!(out["count"], 1, "{out}");
        s.execute("file.activate", &json!({"index": 1})).unwrap();
        let sid = StoryId(b["story"].as_u64().unwrap());
        assert_eq!(s.doc().unwrap().doc.stories[&sid].text, "one cow");
    }

    /// A whole-document Change All whose matches include one across an endnote's return (the frame shows it as a space)
    /// is refused as a whole, as that match alone is: the body text it also matched stays as it was, rather than a
    /// partial Change All report changes the endnote couldn't take.
    #[test]
    fn change_all_with_a_match_across_an_endnotes_return_changes_nothing() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "One  Two."})).unwrap();
        let body = StoryId(a["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": body.0, "anchor": 9, "focus": 9})).unwrap();
        let id = s.execute("endnote.insert", &json!({"text": "One \nTwo"})).unwrap()["id"].as_u64().unwrap();
        let out = s.execute("find.change", &json!({"find": "One  ", "change": "One ", "scope": "document"}));
        assert!(out.is_err(), "refused: {out:?}");
        let d = &s.doc().unwrap().doc;
        assert!(d.stories[&body].text.starts_with("One  Two."), "the body unchanged: {:?}", d.stories[&body].text);
        assert_eq!(d.stories[&body].endnote(id).unwrap().text.text, "One \nTwo", "the endnote unchanged");
    }

    /// An empty endnote has no text to cross into: changing the generated tab before it and the return after it is
    /// put back by the rebuild, not refused, whether by Find/Change or by deleting the selection.
    #[test]
    fn an_empty_endnote_is_not_crossed_by_generated_text_around_it() {
        for by_find in [true, false] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 1})).unwrap();
            let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "ab"})).unwrap();
            let body = StoryId(a["story"].as_u64().unwrap());
            for (at, text) in [(2, "Second"), (1, "")] {
                s.execute("text.select", &json!({"story": body.0, "anchor": at, "focus": at})).unwrap();
                s.execute("endnote.insert", &json!({"text": text})).unwrap();
            }
            let esid = s.doc().unwrap().doc.endnote_story.unwrap();
            let shown = s.doc().unwrap().doc.stories[&esid].text.clone();
            let at = shown.find("\t\n").unwrap();
            let out = if by_find {
                s.execute("find.change", &json!({"find": "^t^p", "change": "", "scope": "story", "story": esid.0}))
            } else {
                s.execute("text.select", &json!({"story": esid.0, "anchor": at, "focus": at + 2})).unwrap();
                s.execute("text.delete", &json!({}))
            };
            assert!(out.is_ok(), "by find {by_find}: {out:?}");
            assert_eq!(s.doc().unwrap().doc.stories[&esid].text, shown, "by find {by_find}: put back by the rebuild");
        }
    }

    /// Insert Endnote where the endnote frame has no room for the new endnote leaves a caret that can be seen (in the
    /// body, after the new reference) and says the endnote is overset, rather than move the caret to where no line shows.
    #[test]
    fn an_overset_new_endnote_keeps_a_visible_caret() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "ab"})).unwrap();
        let body = a["story"].as_u64().unwrap();
        s.execute("text.select", &json!({"story": body, "anchor": 1, "focus": 1})).unwrap();
        // Its end, where the caret would go, is past what the endnote frame holds.
        let out = s.execute("endnote.insert", &json!({"text": "word ".repeat(6000)})).unwrap();
        assert_eq!(out["overset"], true, "{out}");
        let d = s.doc().unwrap().doc.clone();
        let t = s.doc().unwrap().selection.text.unwrap();
        let cs = s.cache.get(&d, t.story, None);
        assert!(crate::compose::caret(&cs, t.focus).is_some(), "the caret has a place on a line: {t:?}");
    }

    /// With Track Changes on, deleting forward a space typed at an endnote's start (before its return, which the frame
    /// shows as a space too) takes out that space and keeps the return.
    #[test]
    fn tracked_forward_delete_of_typing_keeps_an_endnotes_return() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "ab"})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 1, "focus": 1})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "\nX"})).unwrap();
        let (sid, id) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        let entry = s.doc().unwrap().doc.endnote_frame_span(sid, id).unwrap().start;
        s.execute("changes.track", &json!({"on": true})).unwrap();
        s.execute("text.select", &json!({"story": esid.0, "anchor": entry, "focus": entry})).unwrap();
        s.execute("text.insert", &json!({"text": " "})).unwrap();
        assert_eq!(s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text, " \nX");
        s.execute("text.select", &json!({"story": esid.0, "anchor": entry, "focus": entry})).unwrap();
        s.execute("text.delete", &json!({"forward": true})).unwrap();
        assert_eq!(s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text, "\nX");
    }

    /// The input method's delete-surrounding with a commit that the endnote frame refuses changes nothing: the
    /// deletion before it is not left in the endnote.
    #[test]
    fn a_refused_delete_surrounding_leaves_the_endnote_whole() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "ab"})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 1, "focus": 1})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "AB"})).unwrap();
        let (sid, id) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        let entry = s.doc().unwrap().doc.endnote_frame_span(sid, id).unwrap().start;
        // From the heading through "A".
        s.execute("text.select", &json!({"story": esid.0, "anchor": 2, "focus": entry + 1})).unwrap();
        let before = s.doc().unwrap().selection.text;
        let out = s.execute("text.deleteSurrounding", &json!({"after": 1, "commit": "X"}));
        assert!(out.is_err(), "the commit crosses from generated text into the endnote: {out:?}");
        assert_eq!(s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text, "AB");
        assert_eq!(s.doc().unwrap().selection.text, before, "the selection unchanged");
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

    /// Insert Endnote isn't offered in the endnote frame, where it can't put a reference and where it leaves the
    /// caret: the menu says why, and is offered again back in the body.
    #[test]
    fn insert_endnote_is_not_offered_in_the_endnote_frame() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let insert = crate::cmd::find_command("endnote.insert").unwrap();
        assert_eq!((insert.enabled)(&s), Ok(()));
        s.execute("endnote.insert", &json!({"text": "Note."})).unwrap();
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        assert_eq!(s.doc().unwrap().selection.text.unwrap().story, esid, "the caret is in the endnote frame");
        assert_eq!((insert.enabled)(&s), Err("the endnote frame lists the endnotes".to_owned()));
        assert!(s.execute("endnote.insert", &json!({})).is_err());
        s.execute("text.select", &json!({"story": a["story"], "anchor": 1, "focus": 1})).unwrap();
        assert_eq!((insert.enabled)(&s), Ok(()), "offered again in the body");
    }

    /// Rejecting a typed space just before an endnote's return takes out the space, not the return, with the caret
    /// after both: a caret the reject moved doesn't place the deletion.
    #[test]
    fn rejecting_a_space_before_an_endnotes_return_keeps_the_return() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "\nX"})).unwrap();
        let (sid, id) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
        let note = |s: &Session| s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text.clone();
        assert_eq!(note(&s), "\nX");
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        let start = s.doc().unwrap().doc.endnote_frame_span(sid, id).unwrap().start;
        s.execute("changes.track", &json!({"on": true})).unwrap();
        s.execute("text.select", &json!({"story": esid.0, "anchor": start, "focus": start})).unwrap();
        s.execute("text.insert", &json!({"text": " "})).unwrap();
        s.execute("changes.track", &json!({"on": false})).unwrap();
        assert_eq!(note(&s), " \nX", "the space is in the endnote, tracked");
        s.execute("text.select", &json!({"story": esid.0, "anchor": start + 2, "focus": start + 2})).unwrap();
        s.execute("changes.reject", &json!({"story": esid.0, "start": start})).unwrap();
        assert_eq!(note(&s), "\nX", "the space goes and the return stays");
    }

    /// Rejecting a tracked return typed in the endnote frame (where it shows as a space) takes the return out.
    #[test]
    fn rejecting_a_tracked_return_in_the_endnote_frame_takes_it_out() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha."})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 5, "focus": 5})).unwrap();
        let r = s.execute("endnote.insert", &json!({"text": "ab"})).unwrap();
        let (sid, id) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
        let note = |s: &Session| s.doc().unwrap().doc.stories[&sid].endnote(id).unwrap().text.text.clone();
        let esid = s.doc().unwrap().doc.endnote_story.unwrap();
        let start = s.doc().unwrap().doc.endnote_frame_span(sid, id).unwrap().start;
        s.execute("changes.track", &json!({"on": true})).unwrap();
        s.execute("text.select", &json!({"story": esid.0, "anchor": start + 1, "focus": start + 1})).unwrap();
        s.execute("text.insert", &json!({"text": "\n"})).unwrap();
        s.execute("changes.track", &json!({"on": false})).unwrap();
        assert_eq!(note(&s), "a\nb");
        s.execute("changes.reject", &json!({"story": esid.0, "start": start + 1})).unwrap();
        assert_eq!(note(&s), "ab");
    }
}
