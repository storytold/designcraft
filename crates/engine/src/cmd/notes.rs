//! Type › Insert Footnote, Document Footnote Options, footnote inspection and editing.

use std::collections::HashMap;

use designcraft_doc::{CellAddr, Document, FootnoteOptions, ParaFormat, SpreadRef, StoryId, TextSel};
use designcraft_geom::Rect;
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc};
use crate::{Result, Session};

/// The footnote commands: insert, delete, list, options and moving between a note and its reference.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "footnote.insert",
            "Insert Footnote",
            ["Type"],
            None,
            "{text?} — a footnote reference at the insertion point; the caret moves into the new footnote's text",
            in_story_text,
            insert
        ),
        cmd!(
            "footnote.options",
            "Document Footnote Options…",
            ["Type"],
            None,
            "{style?: arabic|upperRoman|lowerRoman|upperLetters|lowerLetters|symbols|kanji, startAt?, restart?: never|page|spread|section, prefix?, suffix?, affixIn?: none|reference|text|both, refPosition?: superscript|subscript|normal|otSuperscript, refCharStyle?, paraStyle?, separator?, spaceBefore?, spaceBetween?, firstBaseline?: ascent|capHeight|leading|xHeight|emboxHeight|fixed, firstBaselineMin?, spanColumns?, rule?: {on, weight, color, tint, width, offset, leftIndent}, customMarks?: {marks: [{text, charStyle?}] (at most 64, each at most 32 characters; the character style goes on top of the reference's), after?: double|repeat|counter|numbers (what follows the last mark)} | null (the marks the user defines, used instead of `style`; null: back to `style`)} → the options (no params: just read them)",
            has_doc,
            options
        ),
        cmd!(
            query "footnote.list",
            "Footnotes",
            [],
            None,
            "{story?} → [{story, id, index, anchor, text, page, bounds}] in story order. page is the 0-based absolute page the footnote is laid out on and bounds its area [x0, y0, x1, y1] in spread coordinates, as the PDF export draws it; both are null while the footnote isn't laid out (its reference is overset, or its frame is anchored in text), and page is null on a parent page or the pasteboard",
            has_doc,
            list
        ),
        cmd!("footnote.setText", "Set Footnote Text", [], None, "{story, id, text} — replaces the footnote's text", has_doc, set_text),
        cmd!("footnote.delete", "Delete Footnote", [], None, "{story, id} — deletes the reference (and so the footnote)", has_doc, delete),
        cmd!(
            noundo "footnote.goToReference",
            "Go to Footnote Reference",
            ["Type"],
            None,
            "{} — from footnote text, puts the caret after the footnote's reference",
            in_note,
            go_to_reference
        ),
    ]
}

fn in_story_text(s: &Session) -> std::result::Result<(), String> {
    super::has_text(s)?;
    match s.active().and_then(|d| d.selection.text) {
        Some(t) if t.cell.is_some() => Err("footnotes can't be inserted in table cells or other footnotes".into()),
        _ => Ok(()),
    }
}

fn in_note(s: &Session) -> std::result::Result<(), String> {
    super::has_text(s)?;
    match s.active().and_then(|d| d.selection.text) {
        Some(t) if t.cell.is_some_and(|c| c.footnote_id().is_some()) => Ok(()),
        _ => Err("the insertion point is not in footnote text".into()),
    }
}

fn insert(s: &mut Session, p: &Value) -> Result<Value> {
    let text = super::text_param(p, "text");
    let r = s.edit(|d, sel| {
        let t = sel.text.ok_or_else(|| bad("footnote.insert", "no insertion point"))?;
        let para = ParaFormat { style: d.footnote_options.para_style.clone(), ..Default::default() };
        let st = d.story_mut(t.story).ok_or(designcraft_doc::DocError::NoStory(t.story))?;
        let r = t.range();
        let r = r.start.min(st.len())..r.end.min(st.len());
        st.delete_before_insert(r.clone());
        let id = st.insert_note(r.start, &text, para).ok_or_else(|| bad("footnote.insert", "the story's footnotes don't match their references"))?;
        d.adjust_text_ranges(t.story, r, designcraft_doc::FOOTNOTE_REF.len_utf8());
        sel.text = Some(TextSel { story: t.story, anchor: text.len(), focus: text.len(), frame: t.frame, cell: Some(CellAddr::footnote(id)) });
        Ok(json!({"story": t.story.0, "id": id}))
    })?;
    s.typing_format = None;
    Ok(r)
}

/// Overlay `p` onto `base` (objects merge key by key).
fn merge(base: &mut Value, p: &Value) {
    match (base, p) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(k) {
                    Some(slot) if slot.is_object() && v.is_object() => merge(slot, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, v) => *b = v.clone(),
    }
}

/// `footnote.options`: the document's footnote options, changed by the keys given (custom marks
/// checked only when they change) in one undo step → the options as they are now.
fn options(s: &mut Session, p: &Value) -> Result<Value> {
    let cur = s.doc()?.doc.footnote_options.clone();
    if p.as_object().is_none_or(|o| o.is_empty()) {
        return Ok(serde_json::to_value(&cur).unwrap_or_default());
    }
    let mut v = serde_json::to_value(&cur).unwrap_or_default();
    merge(&mut v, p);
    let next: FootnoteOptions = serde_json::from_value(v).map_err(|e| bad("footnote.options", e.to_string()))?;
    // Only marks that change are checked: a mark's character style deleted since doesn't stop
    // other changes (the mark then takes the reference's style alone).
    if next.custom_marks != cur.custom_marks
        && let Some(c) = &next.custom_marks
    {
        check_marks(c, &s.doc()?.doc)?;
    }
    let new_style = (next.para_style != cur.para_style).then(|| next.para_style.clone());
    if let Some(name) = &new_style
        && s.doc()?.doc.styles.para(name).is_none()
    {
        return Err(bad("footnote.options", format!("no paragraph style `{name}`")));
    }
    let out = serde_json::to_value(&next).unwrap_or_default();
    if next != cur {
        s.edit(|d, _| {
            if let Some(name) = &new_style {
                restyle_notes(d, name);
            }
            d.footnote_options = next;
            Ok(Value::Null)
        })?;
    }
    Ok(out)
}

/// Give every footnote, wherever it is (table cells too), paragraph style `name`. Overrides stay.
fn restyle_notes(d: &mut Document, name: &str) {
    // Only stories that can hold a footnote, so the others aren't copied.
    let ids: Vec<StoryId> = d.stories.iter().filter(|(_, st)| !st.notes.is_empty() || !st.tables.is_empty()).map(|(id, _)| *id).collect();
    for sid in ids {
        let Some(story) = d.story_mut(sid) else { continue };
        story.for_each_text_mut(&mut |st| {
            let ids: Vec<u64> = st.notes.iter().map(|n| n.id).collect();
            for id in ids {
                let Some(note) = st.note_mut(id) else { continue };
                for p in &mut note.text.paras {
                    p.style = name.to_string();
                }
                note.text.rev = note.text.rev.wrapping_add(1);
            }
        });
    }
}

/// Custom footnote marks a command may set: within the caps, each with text, and character styles
/// the document has.
fn check_marks(c: &designcraft_doc::CustomMarks, d: &designcraft_doc::Document) -> Result<()> {
    const CMD: &str = "footnote.options";
    if c.marks.len() > designcraft_doc::MAX_CUSTOM_MARKS {
        return Err(bad(CMD, format!("at most {} custom marks", designcraft_doc::MAX_CUSTOM_MARKS)));
    }
    for m in &c.marks {
        if m.text.is_empty() {
            return Err(bad(CMD, "a custom mark needs text"));
        }
        if m.text.chars().count() > designcraft_doc::MAX_MARK_CHARS {
            return Err(bad(CMD, format!("a custom mark has at most {} characters", designcraft_doc::MAX_MARK_CHARS)));
        }
        if m.char_style.chars().count() > designcraft_doc::MAX_MARK_STYLE_CHARS {
            return Err(bad(CMD, format!("a custom mark's character style name has at most {} characters", designcraft_doc::MAX_MARK_STYLE_CHARS)));
        }
        if m.char_style != designcraft_doc::NO_CHAR_STYLE && d.styles.char_style(&m.char_style).is_none() {
            return Err(bad(CMD, format!("no character style `{}`", m.char_style)));
        }
    }
    Ok(())
}

fn story_id(p: &Value, cmd: &str) -> Result<StoryId> {
    p.get("story").and_then(Value::as_u64).map(StoryId).ok_or_else(|| bad(cmd, "missing story"))
}

fn note_id(p: &Value, cmd: &str) -> Result<u64> {
    p.get("id").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "missing id"))
}

/// Moves a caret or selection in story `sid`'s own text (not a cell or note) back by the length of `range` when it lies
/// after `range.start`, or to `range.start` when it lies inside `range`.
pub(super) fn follow_delete(sel: &mut designcraft_doc::Selection, sid: StoryId, range: std::ops::Range<usize>) {
    if let Some(t) = sel.text.as_mut().filter(|t| t.story == sid && t.cell.is_none()) {
        let back = |i: usize| if i > range.start { i - (i - range.start).min(range.len()) } else { i };
        t.anchor = back(t.anchor);
        t.focus = back(t.focus);
    }
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let d = &s.doc()?.doc;
    let only = p.get("story").and_then(Value::as_u64).map(StoryId);
    let mut out = Vec::new();
    for st in d.stories.values().filter(|st| only.is_none_or(|o| o == st.id)) {
        let placed = if st.notes.is_empty() { HashMap::new() } else { placed_notes(s, d, st.id) };
        for (k, n) in st.notes.iter().enumerate() {
            let (page, bounds) = placed.get(&n.id).map_or((None, None), |(page, r)| (*page, Some([r.x0, r.y0, r.x1, r.y1])));
            out.push(json!({
                "story": st.id.0, "id": n.id, "index": k, "anchor": st.note_anchor(n.id), "text": n.text.text,
                "page": page, "bounds": bounds,
            }));
        }
    }
    Ok(Value::Array(out))
}

/// Footnote id → (the 0-based absolute page under its centre, if any; its area in spread
/// coordinates) for the footnotes of a story laid out in frames on a spread. Frame inner space maps
/// to the spread as the PDF writer draws it. A footnote laid out in more than one place keeps the
/// first.
fn placed_notes(s: &Session, d: &Document, sid: StoryId) -> HashMap<u64, (Option<usize>, Rect)> {
    let cs = s.cache.get(d, sid, None);
    let mut out = HashMap::new();
    for ft in cs.frames.iter().filter(|ft| !ft.notes.is_empty()) {
        // A frame anchored in text is on no spread of its own: its footnotes stay unplaced.
        let Some(loc) = d.find(ft.frame) else { continue };
        let Some(item) = d.item_at(&loc) else { continue };
        let xf = d.parent_xf(&loc) * d.text_xf(item);
        let pages = match (loc.spread, d.spread(loc.spread)) {
            (SpreadRef::Doc(si), Some(sp)) => Some((d.first_page_of_spread(si), &sp.pages)),
            _ => None,
        };
        for n in &ft.notes {
            let r = xf.transform_rect_bbox(n.rect);
            let c = r.center();
            // Unlike `page_at_x`, a footnote on the pasteboard is on no page.
            let page = pages.and_then(|(first, pages)| {
                let i = pages.iter().position(|pg| c.x >= pg.x && c.x < pg.x + pg.width && c.y >= 0.0 && c.y < pg.height)?;
                Some(first.saturating_add(i))
            });
            out.entry(n.id).or_insert((page, r));
        }
    }
    out
}

fn set_text(s: &mut Session, p: &Value) -> Result<Value> {
    let sid = story_id(p, "footnote.setText")?;
    let id = note_id(p, "footnote.setText")?;
    let text = super::text_param(p, "text");
    s.edit(|d, sel| {
        let st = d.story_mut(sid).ok_or(designcraft_doc::DocError::NoStory(sid))?;
        let n = st.note_mut(id).ok_or_else(|| bad("footnote.setText", format!("no footnote {id}")))?;
        let len = n.text.len();
        n.text.replace(0..len, &text);
        // A caret in the replaced text goes to its end.
        if let Some(t) = sel.text.as_mut().filter(|t| t.story == sid && t.cell == Some(CellAddr::footnote(id))) {
            (t.anchor, t.focus) = (n.text.len(), n.text.len());
        }
        Ok(Value::Null)
    })
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let sid = story_id(p, "footnote.delete")?;
    let id = note_id(p, "footnote.delete")?;
    let moved = s.edit(|d, sel| {
        let st = d.story_mut(sid).ok_or(designcraft_doc::DocError::NoStory(sid))?;
        let at = st.note_anchor(id).ok_or_else(|| bad("footnote.delete", format!("no footnote {id}")))?;
        let len = designcraft_doc::FOOTNOTE_REF.len_utf8();
        follow_delete(sel, sid, at..at + len);
        st.delete(at..at + len);
        d.adjust_text_ranges(sid, at..at + len, 0);
        let moved = sel.text.is_some_and(|t| t.story == sid && t.cell == Some(CellAddr::footnote(id)));
        if moved {
            sel.text = Some(TextSel::caret(sid, at));
        }
        Ok(moved)
    })?;
    if moved {
        s.typing_format = None;
    }
    Ok(Value::Null)
}

fn go_to_reference(s: &mut Session, _: &Value) -> Result<Value> {
    let st = s.doc_mut()?;
    let t = st.selection.text.ok_or_else(|| bad("footnote.goToReference", "no caret"))?;
    let id = t.cell.and_then(|c| c.footnote_id()).ok_or_else(|| bad("footnote.goToReference", "not in footnote text"))?;
    let at = st.doc.story(t.story).and_then(|x| x.note_anchor(id)).ok_or_else(|| bad("footnote.goToReference", "footnote not found"))?;
    let pos = at + designcraft_doc::FOOTNOTE_REF.len_utf8();
    st.selection.text = Some(TextSel { anchor: pos, focus: pos, cell: None, ..t });
    st.bump_revision();
    s.typing_format = None;
    Ok(json!({"story": t.story.0, "pos": pos}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_with_text() -> (Session, StoryId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 400], "content": "text", "text": "Body text with a note here."})).unwrap();
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        (s, sid)
    }

    #[test]
    fn insert_type_and_undo_footnotes() {
        let (mut s, sid) = session_with_text();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 16, "focus": 16})).unwrap();
        let r = s.execute("footnote.insert", &json!({})).unwrap();
        let id = r["id"].as_u64().unwrap();
        // Typing goes into the footnote.
        s.execute("text.insert", &json!({"text": "A source."})).unwrap();
        let st = s.doc().unwrap().doc.story(sid).unwrap().clone();
        assert_eq!(st.notes.len(), 1);
        assert_eq!(st.notes[0].text.text, "A source.");
        assert_eq!(st.text.matches(designcraft_doc::FOOTNOTE_REF).count(), 1);
        // The footnote is laid out in the frame.
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, sid, None);
        assert_eq!(cs.frames[0].notes.len(), 1);
        // Back to the reference.
        let r = s.execute("footnote.goToReference", &json!({})).unwrap();
        assert_eq!(r["pos"], json!(16 + designcraft_doc::FOOTNOTE_REF.len_utf8()));
        // Listing, editing, options.
        let l = s.execute("footnote.list", &json!({})).unwrap();
        assert_eq!(l[0]["text"], "A source.");
        s.execute("footnote.setText", &json!({"story": sid.0, "id": id, "text": "Changed."})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().notes[0].text.text, "Changed.");
        let o = s.execute("footnote.options", &json!({"style": "lowerRoman", "rule": {"width": 100.0}})).unwrap();
        assert_eq!(o["style"], "lowerRoman");
        assert_eq!(o["rule"]["width"], 100.0);
        assert_eq!(o["rule"]["on"], true);
        assert!(s.execute("footnote.options", &json!({"restart": "bogus"})).is_err());
        // Deleting removes the reference; undo brings everything back.
        s.execute("footnote.delete", &json!({"story": sid.0, "id": id})).unwrap();
        assert!(s.doc().unwrap().doc.story(sid).unwrap().notes.is_empty());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().notes.len(), 1);
    }

    /// Footnote Options' paragraph style formats every footnote, not only the ones inserted
    /// after it is chosen; overrides on the footnote text stay.
    #[test]
    fn a_new_footnote_paragraph_style_restyles_existing_footnotes() {
        let (mut s, sid) = session_with_text();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 16, "focus": 16})).unwrap();
        let id = s.execute("footnote.insert", &json!({"text": "An existing note."})).unwrap()["id"].as_u64().unwrap();
        s.edit(|d, _| {
            let note = d.story_mut(sid).and_then(|st| st.note_mut(id)).ok_or(crate::EngineError::NoDocument)?;
            note.text.format_chars(0..2, |f| f.over.language = Some("German: 2006 Reform".into()));
            note.text.format_paras(0..1, |f| f.para.left_indent = Some(5.0));
            Ok(Value::Null)
        })
        .unwrap();
        let height = |s: &mut Session| {
            let b = s.execute("footnote.list", &json!({})).unwrap()[0]["bounds"].clone();
            b[3].as_f64().unwrap() - b[1].as_f64().unwrap()
        };
        let before = s.doc().unwrap().doc.story(sid).unwrap().notes[0].text.clone();
        let tall = height(&mut s);
        s.execute("style.paragraph.create", &json!({"name": "Small", "chars": {"size": 6.0}})).unwrap();
        s.execute("footnote.options", &json!({"paraStyle": "Small"})).unwrap();
        let after = s.doc().unwrap().doc.story(sid).unwrap().notes[0].text.clone();
        assert_eq!(after.paras[0].style, "Small");
        assert_eq!(after.paras[0].para, before.paras[0].para, "paragraph overrides stay");
        assert!(after.runs().map(|(r, f)| (r, f.over.clone())).eq(before.runs().map(|(r, f)| (r, f.over.clone()))), "character overrides stay");
        assert!(height(&mut s) < tall, "the footnote is set in the smaller style");
        // One undo step, and a style the document doesn't have changes nothing.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().notes[0].text.paras, before.paras);
        assert!(s.execute("footnote.options", &json!({"paraStyle": "Nope"})).is_err());
    }

    #[test]
    fn footnote_caret_moves_drop_the_pending_typing_format() {
        let (mut s, sid) = session_with_text();
        let pending = |s: &mut Session| {
            s.execute("type.char", &json!({"attrs": {"size": 30}})).unwrap();
            assert!(s.typing_format.is_some());
        };
        // Formatting chosen in footnote text, then away to the reference and back to the same caret (a new
        // footnote takes the deleted one's id): typing there is in the footnote text's own format.
        s.execute("text.select", &json!({"story": sid.0, "anchor": 16, "focus": 16})).unwrap();
        let id = s.execute("footnote.insert", &json!({"text": "A source."})).unwrap()["id"].as_u64().unwrap();
        pending(&mut s);
        s.execute("footnote.goToReference", &json!({})).unwrap();
        s.execute("footnote.delete", &json!({"story": sid.0, "id": id})).unwrap();
        let again = s.execute("footnote.insert", &json!({"text": "A source."})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(again, id);
        s.execute("text.insert", &json!({"text": "x"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().notes[0].text.char_format_at(10).over.size, None);
        // Each command that moves the caret drops it.
        pending(&mut s);
        s.execute("footnote.goToReference", &json!({})).unwrap();
        assert!(s.typing_format.is_none(), "footnote.goToReference");
        pending(&mut s);
        let id = s.execute("footnote.insert", &json!({"text": "y"})).unwrap()["id"].as_u64().unwrap();
        assert!(s.typing_format.is_none(), "footnote.insert");
        pending(&mut s);
        s.execute("footnote.delete", &json!({"story": sid.0, "id": id})).unwrap();
        assert!(s.typing_format.is_none(), "footnote.delete");
    }

    /// footnote.list says where each footnote is laid out: its page, and its area in spread
    /// coordinates, here on the left and right pages of one spread.
    #[test]
    fn list_gives_each_footnote_page_and_bounds() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let mut stories = Vec::new();
        for page in [1, 2] {
            let (si, pi) = d.page_loc(page).unwrap();
            let x = d.spreads[si].pages[pi].x;
            let r = s
                .execute("frame.create", &json!({"spread": si, "rect": [x + 72.0, 72, x + 300.0, 400], "content": "text", "text": "Body text."}))
                .unwrap();
            s.execute("text.select", &json!({"story": r["story"], "anchor": 4, "focus": 4})).unwrap();
            s.execute("footnote.insert", &json!({"text": "A note."})).unwrap();
            stories.push((r["story"].clone(), page, x));
        }
        let l = s.execute("footnote.list", &json!({})).unwrap();
        let l = l.as_array().unwrap();
        assert_eq!(l.len(), 2, "{l:?}");
        for (story, page, x) in stories {
            let n = l.iter().find(|n| n["story"] == story).unwrap();
            assert_eq!(n["text"], "A note.", "the other fields stay: {n}");
            assert_eq!(n["index"], 0, "{n}");
            assert_eq!(n["page"], page, "{n}");
            let b: Vec<f64> = n["bounds"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
            assert!(b[0] >= x + 72.0 - 0.01 && b[2] <= x + 300.0 + 0.01 && b[0] < b[2], "inside its frame, in spread coordinates: {n}");
            assert!((b[3] - 400.0).abs() < 0.01, "stacked against the frame bottom: {n}");
            assert!(b[1] > 300.0 && b[1] < b[3], "a line or two tall: {n}");
        }
    }

    /// A footnote whose reference is overset isn't laid out: it is still listed, with no page or
    /// bounds.
    #[test]
    fn list_gives_no_place_for_an_overset_footnote() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let text = "Words that fit. ".to_string() + &"More words that do not fit in this small frame. ".repeat(20);
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 160], "content": "text", "text": text})).unwrap();
        let story = r["story"].clone();
        for at in [4, text.len() - 2] {
            s.execute("text.select", &json!({"story": story, "anchor": at, "focus": at})).unwrap();
            s.execute("footnote.insert", &json!({"text": "A note."})).unwrap();
        }
        assert!(!s.execute("story.get", &json!({"story": story})).unwrap()["overset"].is_null());
        let l = s.execute("footnote.list", &json!({"story": story})).unwrap();
        let l = l.as_array().unwrap();
        assert_eq!(l.len(), 2, "{l:?}");
        assert_eq!(l[0]["page"], 0, "the first is laid out: {l:?}");
        assert!(l[0]["bounds"].is_array(), "{l:?}");
        assert_eq!(l[1]["text"], "A note.", "the overset one is listed: {l:?}");
        assert_eq!(l[1]["page"], json!(null), "{l:?}");
        assert_eq!(l[1]["bounds"], json!(null), "{l:?}");
    }

    #[test]
    fn not_in_cells() {
        let (mut s, sid) = session_with_text();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("footnote.insert", &json!({"text": "x"})).unwrap();
        // Caret is now in footnote text: no nested footnotes.
        assert!(s.execute("footnote.insert", &json!({})).is_err());
    }

    /// Custom marks through the command: set (one undo step), read back, refused past the caps or
    /// with a missing character style, and cleared with null.
    #[test]
    fn custom_marks_are_set_checked_and_cleared() {
        let (mut s, sid) = session_with_text();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 4, "focus": 4})).unwrap();
        s.execute("footnote.insert", &json!({"text": "x"})).unwrap();
        let set = json!({"customMarks": {"marks": [{"text": "\u{266A}"}, {"text": "[ii]"}], "after": "counter"}});
        let r = s.execute("footnote.options", &set).unwrap();
        assert_eq!(r["customMarks"]["marks"][1]["text"], "[ii]");
        assert_eq!(r["customMarks"]["after"], "counter");
        let o = s.doc().unwrap().doc.footnote_options.clone();
        assert_eq!(o.label(1, false), "\u{266A}");
        assert_eq!(o.label(3, false), "\u{266A}2");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.footnote_options.custom_marks.is_none(), "one undo step");
        s.execute("edit.redo", &json!({})).unwrap();
        // Refused, leaving the marks as they were.
        let too_many: Vec<Value> = (0..65).map(|i| json!({"text": i.to_string()})).collect();
        for bad in [
            json!({"customMarks": {"marks": too_many}}),
            json!({"customMarks": {"marks": [{"text": "x".repeat(33)}]}}),
            json!({"customMarks": {"marks": [{"text": ""}]}}),
            json!({"customMarks": {"marks": [{"text": "a", "charStyle": "Nonexistent"}]}}),
            json!({"customMarks": {"marks": [{"text": "a"}], "after": "sideways"}}),
        ] {
            assert!(s.execute("footnote.options", &bad).is_err(), "{bad}");
        }
        assert_eq!(s.doc().unwrap().doc.footnote_options.label(2, false), "[ii]");
        // An existing character style is accepted.
        s.execute("style.character.create", &json!({"name": "Music"})).unwrap();
        s.execute("footnote.options", &json!({"customMarks": {"marks": [{"text": "\u{266B}", "charStyle": "Music"}]}})).unwrap();
        assert_eq!(s.doc().unwrap().doc.footnote_options.mark_style(1).as_deref(), Some("Music"));
        // null: back to the numbering style.
        s.execute("footnote.options", &json!({"customMarks": null})).unwrap();
        assert_eq!(s.doc().unwrap().doc.footnote_options.label(1, false), "1");
    }

    /// A mark's character style deleted since doesn't stop other footnote options changing, nor
    /// the same marks being sent again (as the dialog does); new marks are still checked.
    #[test]
    fn a_deleted_mark_style_does_not_stop_other_changes() {
        let (mut s, _) = session_with_text();
        s.execute("style.character.create", &json!({"name": "Music"})).unwrap();
        let marks = json!({"marks": [{"text": "\u{266B}", "charStyle": "Music"}]});
        s.execute("footnote.options", &json!({"customMarks": marks})).unwrap();
        // A delete points the marks at the replacement; a file can still name a style it lacks.
        s.edit(|d, _| {
            d.styles_mut().character.retain(|c| c.name != "Music");
            Ok(())
        })
        .unwrap();
        s.execute("footnote.options", &json!({"startAt": 5})).unwrap();
        s.execute("footnote.options", &json!({"customMarks": marks, "prefix": "("})).unwrap();
        let o = s.doc().unwrap().doc.footnote_options.clone();
        assert_eq!((o.start_at, o.prefix.as_str()), (5, "("));
        let other = json!({"marks": [{"text": "x", "charStyle": "Music"}]});
        assert!(s.execute("footnote.options", &json!({"customMarks": other})).is_err(), "new marks are checked");
    }

    #[test]
    fn a_mark_style_name_past_the_cap_is_refused() {
        let (mut s, _) = session_with_text();
        let long = "s".repeat(designcraft_doc::MAX_MARK_STYLE_CHARS + 1);
        let longest = "s".repeat(designcraft_doc::MAX_MARK_STYLE_CHARS);
        for name in [&long, &longest] {
            s.execute("style.character.create", &json!({"name": name})).unwrap();
        }
        let marks = |name: &str| json!({"customMarks": {"marks": [{"text": "*", "charStyle": name}]}});
        assert!(s.execute("footnote.options", &marks(&long)).is_err());
        s.execute("footnote.options", &marks(&longest)).unwrap();
    }

    #[test]
    fn huge_start_at_does_not_overflow() {
        let (mut s, sid) = session_with_text();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 16, "focus": 16})).unwrap();
        s.execute("footnote.insert", &json!({"text": "x"})).unwrap();
        s.execute("footnote.options", &json!({"startAt": 4294967295u32})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, sid, None);
        assert_eq!(cs.frames[0].notes.len(), 1);
    }

    #[test]
    fn deleting_a_footnote_keeps_the_caret_on_its_character() {
        let n = designcraft_doc::FOOTNOTE_REF.len_utf8();
        // (anchor, focus) in the story text before the delete, then after it.
        for (before, after) in [((17 + n, 21 + n), (17, 21)), ((5, 21 + n), (5, 21)), ((5, 5), (5, 5)), ((16 + n, 16 + n), (16, 16))] {
            let (mut s, sid) = session_with_text();
            s.execute("text.select", &json!({"story": sid.0, "anchor": 16, "focus": 16})).unwrap();
            let id = s.execute("footnote.insert", &json!({"text": "x"})).unwrap()["id"].as_u64().unwrap();
            s.execute("text.select", &json!({"story": sid.0, "anchor": before.0, "focus": before.1})).unwrap();
            s.execute("footnote.delete", &json!({"story": sid.0, "id": id})).unwrap();
            let t = s.doc().unwrap().selection.text.unwrap();
            assert_eq!((t.anchor, t.focus), after, "selected {before:?}");
        }
    }

    #[test]
    fn replacing_footnote_text_puts_its_caret_at_the_end() {
        let (mut s, sid) = session_with_text();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 16, "focus": 16})).unwrap();
        let id = s.execute("footnote.insert", &json!({"text": "abcd"})).unwrap()["id"].as_u64().unwrap();
        // The caret between "c" and "d" is inside the second "é" of the new text.
        let t = s.doc().unwrap().selection.text.unwrap();
        assert_eq!(t.cell, Some(CellAddr::footnote(id)));
        s.doc_mut().unwrap().selection.text = Some(TextSel { anchor: 3, focus: 3, ..t });
        s.execute("footnote.setText", &json!({"story": sid.0, "id": id, "text": "éé"})).unwrap();
        let t = s.doc().unwrap().selection.text.unwrap();
        assert_eq!((t.anchor, t.focus), (4, 4));
        s.execute("text.delete", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().notes[0].text.text, "é");
    }
}
