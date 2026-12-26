//! Type › Track Changes: record edits as inserted / deleted text; accept or reject them.

use designcraft_doc::{ChangeMark, Document, Selection, Story, StoryId};
use serde_json::{Value, json};

use super::{CommandSpec, cmd, has_doc};
use crate::{Result, Session};

/// Returns the new start of text after `r` and the list of physically removed byte ranges (in original offsets, last first)
/// so callers can reconcile document-level text ranges.
pub(crate) fn mark_deleted_reporting(st: &mut Story, r: std::ops::Range<usize>) -> (usize, Vec<std::ops::Range<usize>>) {
    if r.is_empty() {
        return (r.start, Vec::new());
    }
    // Inserted pieces inside the range go away; the rest is marked deleted.
    let mut ins: Vec<std::ops::Range<usize>> = st
        .runs()
        .filter(|(rr, f)| f.over.change == Some(ChangeMark::Inserted) && rr.start < r.end && rr.end > r.start)
        .map(|(rr, _)| rr.start.max(r.start)..rr.end.min(r.end))
        .collect();
    let mut end = r.end;
    ins.sort_by_key(|x| std::cmp::Reverse(x.start));
    let removed = ins.clone();
    for x in ins {
        st.delete(x.clone());
        end -= x.len();
    }
    if end > r.start {
        st.format_chars(r.start..end, |f| f.over.change = Some(ChangeMark::Deleted));
    }
    (end, removed)
}

/// Mark `r` deleted (text this session inserted while tracking is simply removed). Returns where
/// the text after the range now starts.
#[cfg(test)]
pub(crate) fn mark_deleted(st: &mut Story, r: std::ops::Range<usize>) -> usize {
    mark_deleted_reporting(st, r).0
}

/// Ranges of `mark` in `st`, last first.
fn ranges(st: &Story, mark: ChangeMark) -> Vec<std::ops::Range<usize>> {
    let mut v: Vec<std::ops::Range<usize>> = st.runs().filter(|(_, f)| f.over.change == Some(mark)).map(|(r, _)| r).collect();
    v.sort_by_key(|r| std::cmp::Reverse(r.start));
    v
}

/// Accept (or reject) every change in `sid`: in its own text unless `notes_only`, and in its endnotes. Text taken out of
/// an endnote is added to `taken` (story, endnote id, range in the endnote's text), so the caller can keep a caret in the
/// endnote frame where it was in its endnote.
fn resolve(
    d: &mut Document,
    sel: &mut Selection,
    sid: StoryId,
    accept: bool,
    notes_only: bool,
    taken: &mut Vec<(StoryId, u64, std::ops::Range<usize>)>,
) -> usize {
    let (remove, keep) = if accept { (ChangeMark::Deleted, ChangeMark::Inserted) } else { (ChangeMark::Inserted, ChangeMark::Deleted) };
    let (removed, keep_count) = if notes_only {
        (Vec::new(), 0)
    } else {
        let st = match d.story(sid) {
            Some(st) => st,
            None => return 0,
        };
        (ranges(st, remove), ranges(st, keep).len())
    };
    let mut n = removed.len() + keep_count;
    if let Some(st) = d.story_mut(sid).filter(|_| !notes_only) {
        for r in &removed {
            st.delete(r.clone());
        }
        let len = st.len();
        st.format_chars(0..len, |f| {
            if f.over.change.is_some() {
                f.over.change = None;
            }
        });
    }
    for r in removed {
        super::notes::follow_delete(sel, sid, r.clone());
        d.adjust_text_ranges(sid, r, 0);
    }
    // The story's endnotes keep their text apart from it; their changes (typed in the endnote frame with Track
    // Changes on) resolve with the story's.
    let marked: Vec<u64> = d
        .story(sid)
        .map_or_else(Vec::new, |st| st.endnotes.iter().filter(|e| e.text.runs().any(|(_, f)| f.over.change.is_some())).map(|e| e.id).collect());
    for id in marked {
        if let Some(note) = d.story_mut(sid).and_then(|st| st.endnote_mut(id)) {
            let t = &mut note.text;
            let removed = ranges(t, remove);
            n += removed.len() + ranges(t, keep).len();
            taken.extend(removed.iter().map(|r| (sid, id, r.clone())));
            for r in removed {
                t.delete(r);
            }
            let len = t.len();
            t.format_chars(0..len, |f| f.over.change = None);
        }
    }
    n
}

/// Accept or reject the one change at `start` in story `story`.
fn one(s: &mut Session, p: &Value, accept: bool) -> Result<Value> {
    let id = if accept { "changes.accept" } else { "changes.reject" };
    let sid = p.get("story").and_then(Value::as_u64).map(StoryId).ok_or_else(|| super::bad(id, "`story` required"))?;
    let start = p.get("start").and_then(Value::as_u64).ok_or_else(|| super::bad(id, "`start` required"))? as usize;
    s.edit_noting(|d, sel, frame_edits| {
        let (r, mark) = {
            let st = d.story(sid).ok_or_else(|| super::bad(id, "no such story"))?;
            st.runs()
                .find(|(r, f)| matches!(f.over.change, Some(ChangeMark::Inserted | ChangeMark::Deleted)) && r.start <= start && start < r.end)
                .map(|(r, f)| (r, f.over.change.unwrap_or_default()))
                .ok_or_else(|| super::bad(id, "no change there"))?
        };
        // Accepting a deletion or rejecting an insertion removes the text; otherwise it stays, unmarked.
        let delete = (mark == ChangeMark::Deleted) == accept;
        if let Some(st) = d.story_mut(sid) {
            if delete {
                st.delete(r.clone());
            } else {
                st.format_chars(r.clone(), |f| f.over.change = None);
            }
        }
        if delete {
            // In the endnote frame the removed range places the edit: the caret, moved by the removal, doesn't end new
            // text there.
            if d.endnote_story == Some(sid) {
                *frame_edits = Some(vec![designcraft_doc::TextEdit { old: r.clone(), new_len: 0, as_stored: true }]);
            }
            super::notes::follow_delete(sel, sid, r.clone());
            d.adjust_text_ranges(sid, r.clone(), 0);
        }
        if let Some(t) = &mut sel.text
            && t.story == sid
            && t.cell.is_none()
        {
            let len = d.story(sid).map_or(0, |x| x.len());
            t.anchor = t.anchor.min(len);
            t.focus = t.focus.min(len);
        }
        Ok(json!({"start": r.start, "end": r.end}))
    })
    .map(|(r, _)| r)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("changes.track", "Track Changes", ["Type", "Track Changes"], None, "{on?: bool (default: toggle)}", has_doc, |s, p| {
            let cur = s.doc()?.doc.settings.track_changes;
            let on = p.get("on").and_then(Value::as_bool).unwrap_or(!cur);
            s.edit(|d, _| {
                d.settings.track_changes = on;
                Ok(json!({"on": on}))
            })
        }),
        cmd!(query "changes.list", "Changes", [], None, "{} → [{story, start, end, kind: inserted|deleted, text}]", has_doc, |s, _| {
            let d = &s.doc()?.doc;
            let mut out = Vec::new();
            for st in d.stories.values() {
                for (r, f) in st.runs() {
                    let kind = match f.over.change {
                        Some(ChangeMark::Inserted) => "inserted",
                        Some(ChangeMark::Deleted) => "deleted",
                        _ => continue,
                    };
                    out.push(json!({"story": st.id.0, "start": r.start, "end": r.end, "kind": kind, "text": st.text[r].to_string()}));
                }
            }
            Ok(Value::Array(out))
        }),
        cmd!("changes.accept", "Accept Change", [], None, "{story, start} — the change at that position", has_doc, |s, p| one(s, p, true)),
        cmd!("changes.reject", "Reject Change", [], None, "{story, start} — the change at that position", has_doc, |s, p| one(s, p, false)),
        cmd!(
            "changes.acceptAll",
            "Accept All Changes",
            ["Type", "Track Changes"],
            None,
            "{story?} — deleted text goes, added text stays",
            has_doc,
            |s, p| all(s, p, true)
        ),
        cmd!(
            "changes.rejectAll",
            "Reject All Changes",
            ["Type", "Track Changes"],
            None,
            "{story?} — added text goes, deleted text comes back",
            has_doc,
            |s, p| all(s, p, false)
        ),
    ]
}

fn all(s: &mut Session, p: &Value, accept: bool) -> Result<Value> {
    let only = p.get("story").and_then(Value::as_u64).map(StoryId);
    s.edit(|d, sel| {
        // The endnote frame is generated from the endnotes, so its changes are theirs: it isn't resolved (or counted) on
        // its own, and Accept or Reject All in it resolves the endnotes it shows.
        let frame = d.endnote_story;
        let notes_only = only.is_some() && only == frame;
        let ids: Vec<StoryId> = d.stories.keys().copied().filter(|id| Some(*id) != frame && (notes_only || only.is_none_or(|o| o == *id))).collect();
        // A caret in the endnote frame, as which endnote it is in and where in it: the frame is rebuilt from the
        // endnotes, and an endnote resolving takes out, or a body reference taken out with its endnote, moves the
        // others and can renumber them, so a position in the frame alone would point at other text.
        let spans = d.endnote_frame_spans();
        let in_frame = sel.text.filter(|t| t.cell.is_none() && Some(t.story) == frame);
        let place = |x: usize| spans.iter().position(|(_, _, r)| r.start <= x && x <= r.end).map(|k| (k, x - spans[k].2.start));
        let caret = in_frame.map(|t| (place(t.anchor), place(t.focus)));
        let mut taken = Vec::new();
        let mut n = 0;
        for id in ids {
            n += resolve(d, sel, id, accept, notes_only, &mut taken);
        }
        if let (Some(f), Some((anchor, focus))) = (frame, caret) {
            let listed = d.endnote_text(f).len();
            // Where a place in an endnote is in the rebuilt frame: the endnote text taken out before it moves it back;
            // an endnote taken out sends it to the start of the next endnote that stays, or the end of the frame.
            let back = |was: Option<(usize, usize)>, x: usize| -> usize {
                let Some((k, off)) = was else { return x.min(listed) };
                let (owner, id, _) = spans[k];
                let gone: usize =
                    taken.iter().filter(|(o, e, _)| (*o, *e) == (owner, id)).map(|(_, _, r)| off.min(r.end).saturating_sub(r.start.min(off))).sum();
                match d.endnote_frame_span(owner, id) {
                    Some(r) => r.start + (off - gone).min(r.len()),
                    None => spans[k + 1..].iter().find_map(|(o, e, _)| d.endnote_frame_span(*o, *e)).map_or(listed, |r| r.start),
                }
            };
            if let Some(t) = &mut sel.text {
                t.anchor = back(anchor, t.anchor);
                t.focus = back(focus, t.focus);
            }
        }
        // A body-text edit must not clamp a cell or note caret against the body length; a caret in the endnote frame is
        // placed in the frame as it will be rebuilt, above.
        if let Some(t) = &mut sel.text
            && t.cell.is_none()
            && Some(t.story) != frame
            && let Some(st) = d.story(t.story)
        {
            t.anchor = t.anchor.min(st.len());
            t.focus = t.focus.min(st.len());
        }
        Ok(json!({"changes": n}))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn tracked_edits_accept_and_reject() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "The cat sat"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("changes.track", &json!({"on": true})).unwrap();
        // Replace "cat" with "dog", then type and erase a typo (gone without a trace).
        s.execute("text.select", &json!({"story": sid.0, "anchor": 4, "focus": 7})).unwrap();
        s.execute("text.insert", &json!({"text": "dog"})).unwrap();
        s.execute("text.insert", &json!({"text": "x"})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        let text = |s: &Session| s.doc().unwrap().doc.stories[&sid].text.clone();
        assert_eq!(text(&s), "The catdog sat", "deleted text stays (marked)");
        let l = s.execute("changes.list", &json!({})).unwrap();
        assert_eq!(l.as_array().unwrap().len(), 2, "{l}");
        // Deleted text takes no room in the layout.
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, sid, None);
        assert!(cs.frames[0].lines[0].glyphs.iter().any(|g| !g.visible && g.byte >= 4 && g.byte < 7));
        // One at a time: accept the deletion of "cat", then reject the insertion of "dog".
        s.execute("changes.accept", &json!({"story": sid.0, "start": 4})).unwrap();
        assert_eq!(text(&s), "The dog sat");
        s.execute("changes.reject", &json!({"story": sid.0, "start": 4})).unwrap();
        assert_eq!(text(&s), "The  sat");
        assert!(s.execute("changes.accept", &json!({"story": sid.0, "start": 0})).is_err());
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(text(&s), "The catdog sat");
        s.execute("changes.rejectAll", &json!({})).unwrap();
        assert_eq!(text(&s), "The cat sat");
        s.execute("edit.undo", &json!({})).unwrap();
        let exported = s.execute("file.exportText", &json!({"story": sid.0})).unwrap()["text"].as_str().unwrap().to_string();
        assert_eq!(exported, "The dog sat", "deleted text isn't exported");
        s.execute("changes.acceptAll", &json!({})).unwrap();
        assert_eq!(text(&s), "The dog sat");
        assert!(s.execute("changes.list", &json!({})).unwrap().as_array().unwrap().is_empty());
    }

    /// Removing a tracked run follows the selected text by UTF-8 byte offsets, including undo.
    #[test]
    fn resolving_a_removed_change_follows_the_text_selection() {
        use designcraft_doc::ChangeMark;

        for (command, mark) in [
            ("changes.accept", ChangeMark::Deleted),
            ("changes.reject", ChangeMark::Inserted),
            ("changes.acceptAll", ChangeMark::Deleted),
            ("changes.rejectAll", ChangeMark::Inserted),
        ] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            let sid = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "ab猫cdéfg"})).unwrap()["story"]
                .as_u64()
                .unwrap();
            s.edit(|d, _| {
                d.story_mut(designcraft_doc::StoryId(sid)).unwrap().format_chars(2..5, |f| f.over.change = Some(mark));
                Ok(())
            })
            .unwrap();
            s.execute("text.select", &json!({"story": sid, "anchor": 9, "focus": 5})).unwrap();
            let params = if command.ends_with("All") { json!({"story": sid}) } else { json!({"story": sid, "start": 2}) };
            s.execute(command, &params).unwrap();
            assert_eq!(s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text, "abcdéfg", "{command}");
            let selected = s.doc().unwrap().selection.text.unwrap();
            assert_eq!((selected.anchor, selected.focus), (6, 2), "{command}");
            s.execute("edit.undo", &json!({})).unwrap();
            let selected = s.doc().unwrap().selection.text.unwrap();
            assert_eq!((selected.anchor, selected.focus), (9, 5), "undo {command}");
            s.execute("edit.redo", &json!({})).unwrap();
            let selected = s.doc().unwrap().selection.text.unwrap();
            assert_eq!((selected.anchor, selected.focus), (6, 2), "redo {command}");
        }
    }

    /// All-change resolution removes disjoint runs from the end and maps each one once.
    #[test]
    fn resolving_all_changes_follows_multiple_removed_runs() {
        use designcraft_doc::ChangeMark;

        for (command, mark) in [("changes.acceptAll", ChangeMark::Deleted), ("changes.rejectAll", ChangeMark::Inserted)] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            let sid = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "a猫bécδd"})).unwrap()["story"]
                .as_u64()
                .unwrap();
            s.edit(|d, _| {
                let story = d.story_mut(designcraft_doc::StoryId(sid)).unwrap();
                story.format_chars(1..4, |f| f.over.change = Some(mark));
                story.format_chars(5..7, |f| f.over.change = Some(mark));
                Ok(())
            })
            .unwrap();
            s.execute("text.select", &json!({"story": sid, "anchor": 10, "focus": 4})).unwrap();
            s.execute(command, &json!({"story": sid})).unwrap();
            assert_eq!(s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text, "abcδd", "{command}");
            let selected = s.doc().unwrap().selection.text.unwrap();
            assert_eq!((selected.anchor, selected.focus), (5, 1), "{command}");
        }
    }

    /// A body-story change leaves the independent footnote insertion point alone.
    #[test]
    fn resolving_body_changes_keeps_a_footnote_caret() {
        for command in ["changes.accept", "changes.acceptAll"] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            let sid = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "abcd"})).unwrap()["story"]
                .as_u64()
                .unwrap();
            s.execute("text.select", &json!({"story": sid, "anchor": 4, "focus": 4})).unwrap();
            s.execute("footnote.insert", &json!({"text": "Footnote text beyond body"})).unwrap();
            let before = s.doc().unwrap().selection.text.unwrap();
            s.edit(|d, _| {
                d.story_mut(designcraft_doc::StoryId(sid))
                    .unwrap()
                    .format_chars(0..1, |f| f.over.change = Some(designcraft_doc::ChangeMark::Deleted));
                Ok(())
            })
            .unwrap();
            let params = if command.ends_with("All") { json!({"story": sid}) } else { json!({"story": sid, "start": 0}) };
            s.execute(command, &params).unwrap();
            assert_eq!(s.doc().unwrap().selection.text.unwrap(), before, "{command}");
        }
    }
}
