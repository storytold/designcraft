use super::caret::{StoryTarget, next_char, next_word, prev_code_point, prev_word, story_of, story_target};
use super::format::{apply_typing_format, format_targets, live_typing_format};
use super::{Result, Session, TextSel, Value, bad, bool_or, compose, floor_char_boundary, json, ok, str_param};
#[cfg(test)]
use designcraft_doc::StoryId;

// Each command edits a copy-on-write Story snapshot. Reserving its known final text growth
// avoids retaining geometric String spare capacity in every independent undo snapshot.
// General Story insertion keeps its existing amortized-growth policy for mutable builders.
fn reserve_command_text(st: &mut designcraft_doc::Story, additional: usize) -> Result<()> {
    st.text.try_reserve_exact(additional).map_err(|e| crate::EngineError::Other(format!("could not reserve text insertion: {e}")))
}

/// Where typing at `at` follows a note reference, with nothing but text in the position the reference gives in between
/// (no space, no deleted text counted): the position its first word takes, the reference's as drawn (a footnote reference's from
/// Document Footnote Options, `footnote`; an endnote reference's superscript), and the one it takes from its first
/// space or return on, the reference's own (what the text before it has). So the comma between adjacent references is
/// raised with them, and the sentence or paragraph going on after a space or a return is not.
fn after_note_ref(
    st: &designcraft_doc::Story,
    at: usize,
    footnote: designcraft_doc::Position,
) -> Option<(designcraft_doc::Position, Option<designcraft_doc::Position>)> {
    use designcraft_doc::Position;
    // The position of the text passed on the way back to the reference.
    let mut between = None;
    for (i, c) in st.text.get(..at)?.char_indices().rev() {
        let f = st.format_after(i);
        if f.over.change == Some(designcraft_doc::ChangeMark::Deleted) {
            continue;
        }
        let own = f.over.position;
        let given = match c {
            designcraft_doc::FOOTNOTE_REF => footnote,
            designcraft_doc::ENDNOTE_REF => Position::Superscript,
            c if c.is_whitespace() => return None,
            // Text after a reference (the comma between references): keep looking back for the reference.
            _ => {
                let p = own?;
                if between.replace(p).is_some_and(|q| q != p) {
                    return None;
                }
                continue;
            }
        };
        // Text in another position than the reference gives was not raised after it: its position goes on.
        return between.is_none_or(|p| p == given).then_some((given, own));
    }
    None
}

/// Raise typing `at..at + text.len()` that follows a note reference (`after_note_ref`): its first word as the reference,
/// the rest from its first space or return on as the text before the reference.
fn raise_after_note_ref(
    st: &mut designcraft_doc::Story,
    at: usize,
    text: &str,
    (raised, plain): (designcraft_doc::Position, Option<designcraft_doc::Position>),
) {
    let word = text.find(char::is_whitespace).unwrap_or(text.len());
    if word > 0 {
        st.format_chars(at..at + word, |fmt| fmt.over.position = Some(raised));
    }
    if word < text.len() {
        st.format_chars(at + word..at + text.len(), |fmt| fmt.over.position = plain);
    }
}

/// The Start Row a text made of one break character gives a table row.
fn row_start_of(text: &str) -> Option<designcraft_doc::StartParagraph> {
    use designcraft_doc::StartParagraph as S;
    let mut chars = text.chars();
    let start = match chars.next()? {
        designcraft_doc::COLUMN_BREAK => S::NextColumn,
        designcraft_doc::FRAME_BREAK => S::NextFrame,
        designcraft_doc::PAGE_BREAK => S::NextPage,
        designcraft_doc::ODD_PAGE_BREAK => S::NextOddPage,
        designcraft_doc::EVEN_PAGE_BREAK => S::NextEvenPage,
        _ => return None,
    };
    chars.next().is_none().then_some(start)
}

pub(super) fn insert(s: &mut Session, p: &Value) -> Result<Value> {
    let text = crate::cmd::text_param(p, "text");
    let raw = p.get("raw").and_then(Value::as_bool).unwrap_or(false);
    // The Tab key in a table cell moves to the next cell (Shift-Tab: `table.prevCell`); a raw tab
    // (Insert Special Character, the Special Characters panel) is typed. Footnote text is
    // addressed as a cell too: a Tab there is typed.
    if text == "\t" && !raw && s.doc()?.selection.text.is_some_and(|t| t.cell.is_some_and(|c| c.footnote_id().is_none())) {
        return crate::cmd::table::step_cell(s, true);
    }
    // The caret of a cell selection is in its first cell, so this also covers a selected graphic cell.
    // An empty insert over a range is a deletion, so it is refused too.
    if !text.is_empty() || s.doc()?.selection.text.is_some_and(|t| !t.is_caret()) {
        refuse_graphic_cell(s, "text.insert")?;
    }
    // A lone column, frame or page break in a table body cell sets the row's Start Row instead.
    if let Some(start) = row_start_of(&text)
        && let Some(r) = crate::cmd::table::start_caret_row(s, start)
    {
        return r;
    }
    // Typing with one cell selected replaces its text, as InDesign.
    crate::cmd::table::one_selected_cell_to_text(s)?;
    let text = if s.prefs.typographers_quotes && !raw { smart_quotes(s, &text) } else { text };
    let tracking = s.doc()?.doc.settings.track_changes;
    let autocorrect = (s.prefs.autocorrect && !tracking && !raw).then(|| s.prefs.autocorrect_list.clone());
    let typing = live_typing_format(s);
    // A position chosen for the typing wins over the one a note reference before the caret gives.
    let chosen_position = typing.as_ref().is_some_and(|f| s.active().is_some_and(|a| f.sets_position(&a.doc.styles)));
    let mut follows_ref = false;
    let result = s.edit(|d, sel| {
        let t = sel.text.ok_or_else(|| bad("text.insert", "no insertion point"))?;
        let footnote_position = d.footnote_options.ref_position;
        let st = d.text_story_mut(t.story, t.cell).ok_or(designcraft_doc::DocError::NoStory(t.story))?;
        let r = t.range();
        let mut r = r.start.min(st.len())..r.end.min(st.len());
        // Between a break character and its return is the end of that paragraph: typing there goes
        // to the start of the next one.
        if r.is_empty()
            && st.text.get(r.start..).is_some_and(|t| t.starts_with('\n'))
            && st.text.get(..r.start).and_then(|t| t.chars().next_back()).is_some_and(designcraft_doc::is_break_char)
        {
            r = r.start + 1..r.start + 1;
        }
        let mut auto_edit = None;
        // Autocorrect: a word ended by a space or punctuation is looked up.
        if let Some(list) = &autocorrect
            && r.is_empty()
            && text.chars().count() == 1
            && text.chars().all(|c| c.is_whitespace() || c.is_ascii_punctuation())
        {
            let before = &st.text[..r.start];
            let ws = before.char_indices().rev().take_while(|(_, c)| c.is_alphabetic()).last().map(|(i, _)| i);
            if let Some(ws) = ws {
                let word = &before[ws..];
                if let Some((_, to)) = list.iter().find(|(from, _)| from.eq_ignore_ascii_case(word)) {
                    let to = if word.chars().next().is_some_and(char::is_uppercase) {
                        let mut c = to.chars();
                        c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
                    } else {
                        to.clone()
                    };
                    st.replace(ws..r.start, &to);
                    auto_edit = Some((ws..r.start, to.len()));
                    r = ws + to.len()..ws + to.len();
                }
            }
        }
        // A column, frame or page break ends its paragraph.
        let mut text = if text.contains(designcraft_doc::is_break_char) {
            designcraft_doc::end_paragraphs_at_breaks(&text, st.text.get(r.end..).and_then(|t| t.chars().next()))
        } else {
            text.clone()
        };
        // Typing next to a table anchor (in story text or a cell) starts a paragraph of its own.
        let mut trail = 0;
        if !text.is_empty() && st.table_at(r.start).is_some() {
            let pi = st.para_at(r.start);
            let pr = st.para_ranges()[pi].clone();
            let anchor_at = pr.start + st.text[pr.clone()].find(designcraft_doc::TABLE_ANCHOR).unwrap_or(0);
            if r.start <= anchor_at {
                if !text.ends_with('\n') {
                    text.push('\n');
                    trail = 1;
                }
            } else if !text.starts_with('\n') {
                text.insert(0, '\n');
            }
        }
        if tracking && t.cell.is_none() {
            // Track Changes: the replaced text is marked deleted, the typing inserted after it.
            let (at, removed) = crate::cmd::changes::mark_deleted_reporting(st, r.clone());
            reserve_command_text(st, text.len())?;
            let mut fmt = st.insert_format_at(at).clone();
            if let Some(f) = &typing {
                apply_typing_format(&mut fmt, f);
            }
            let after_ref = after_note_ref(st, at, footnote_position);
            follows_ref = after_ref.is_some();
            let after_ref = after_ref.filter(|_| !chosen_position);
            fmt.over.change = Some(designcraft_doc::ChangeMark::Inserted);
            let caption = if r.is_empty() && text.contains('\n') { st.prepare_caption_typing(at) } else { None };
            st.insert_with(at, &text, fmt);
            if let Some(c) = caption {
                st.finish_caption_typing(c, at, &text);
            }
            if let Some(after) = after_ref {
                raise_after_note_ref(st, at, &text, after);
            }
            let pos = at + text.len() - trail;
            sel.text = Some(TextSel { anchor: pos, focus: pos, ..t });

            for rr in removed {
                d.adjust_text_ranges(t.story, rr, 0);
            }
            d.adjust_text_ranges(t.story, at..at, text.len());
            return Ok(json!({"pos": pos}));
        }
        let a = floor_char_boundary(&st.text, r.start.min(st.len()));
        let b = floor_char_boundary(&st.text, r.end.min(st.len())).max(a);
        reserve_command_text(st, text.len().saturating_sub(b - a))?;
        let after_ref = after_note_ref(st, r.start, footnote_position);
        follows_ref = after_ref.is_some();
        let after_ref = after_ref.filter(|_| !chosen_position);
        // A return at a table caption's outer end types past the caption.
        let caption = if r.is_empty() && text.contains('\n') { st.prepare_caption_typing(r.start) } else { None };
        st.replace(r.clone(), &text);
        if let Some(c) = caption {
            st.finish_caption_typing(c, r.start, &text);
        }
        if let Some(f) = &typing
            && !text.is_empty()
        {
            st.format_chars(r.start..r.start + text.len(), |fmt| apply_typing_format(fmt, f));
        }
        if let Some(after) = after_ref
            && !text.is_empty()
        {
            raise_after_note_ref(st, r.start, &text, after);
        }
        let pos = r.start + text.len() - trail;
        sel.text = Some(TextSel { anchor: pos, focus: pos, ..t });
        // Typed text goes into the caret's cell; the cells selected before are left, so a
        // following Backspace edits that text instead of emptying them.
        if !text.is_empty() {
            sel.cells = None;
        }
        if t.cell.is_none() {
            if let Some((range, len)) = auto_edit {
                d.adjust_text_ranges(t.story, range, len);
            }
            d.adjust_text_ranges(t.story, a..b, text.len());
        }
        Ok(json!({"pos": pos}))
    });
    // A preview (IME marked text) leaves the typing format to the text typed in the end.
    if result.is_ok() && s.active().is_none_or(|d| d.interaction.is_none()) {
        // A position chosen after a note reference stays chosen at the new caret: where it is the one the
        // reference gives, the next space would otherwise be taken to end the raised word.
        let caret = s.active().and_then(|d| d.selection.text);
        s.typing_format = typing.filter(|_| chosen_position && follows_ref).zip(caret).map(|(f, at)| f.position_at(at));
    }
    result
}

/// The input method's delete-surrounding: remove `before`/`after` characters (or bytes) around
/// the selection, keeping the selection itself and its direction, then optionally type `commit`
/// over it. One undo step for the whole batch, through the normal command pipeline (preview
/// restoration, panic guard, undo, auto-size and the journal), unlike a private edit.
pub(super) fn delete_surrounding(s: &mut Session, p: &Value) -> Result<Value> {
    refuse_graphic_cell(s, "text.deleteSurrounding")?;
    let count = |key: &str| -> Result<usize> {
        match p.get(key).and_then(Value::as_u64) {
            Some(v) => usize::try_from(v).map_err(|_| bad("text.deleteSurrounding", format!("{key} is out of range"))),
            None => Ok(0),
        }
    };
    let before = count("before")?;
    let after = count("after")?;
    let bytes = p.get("bytes").and_then(Value::as_bool).unwrap_or(false);
    let commit = designcraft_tools::ime_commit_text(p.get("commit").and_then(Value::as_str).unwrap_or(""));
    // What the request removes, from the committed text as it is now: the ranges exclude the
    // selection and any pre-edit (a pre-edit is only a preview, never in the story).
    let (before_range, after_range, tracking, length_before) = {
        let st = s.doc()?;
        let t = st.selection.text.ok_or_else(|| bad("text.deleteSurrounding", "no text insertion point"))?;
        let story = st.doc.text_story(t.story, t.cell).ok_or(designcraft_doc::DocError::NoStory(t.story))?;
        let (before_range, after_range) = crate::ime_delete_ranges(&story.text, t.anchor, t.focus, before, after, bytes)
            .ok_or_else(|| bad("text.deleteSurrounding", "the IME text selection is not on character boundaries"))?;
        (before_range, after_range, st.doc.settings.track_changes && t.cell.is_none(), story.text.len())
    };
    s.edit(|d, sel| {
        let t = sel.text.ok_or_else(|| bad("text.deleteSurrounding", "no text insertion point"))?;
        let (shift, after_removed, before_removed) = {
            let story = d.text_story_mut(t.story, t.cell).ok_or(designcraft_doc::DocError::NoStory(t.story))?;
            let after_removed = if !after_range.is_empty() {
                if tracking {
                    let (_, removed) = crate::cmd::changes::mark_deleted_reporting(story, after_range.clone());
                    removed
                } else {
                    story.delete(after_range.clone());
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            let (shift, before_removed) = if !before_range.is_empty() {
                if tracking {
                    // Tracked changes keep the text and mark it deleted: the selection does not move.
                    let (new_end, removed) = crate::cmd::changes::mark_deleted_reporting(story, before_range.clone());
                    (before_range.end.saturating_sub(new_end), removed)
                } else {
                    story.delete(before_range.clone());
                    (before_range.len(), Vec::new())
                }
            } else {
                (0, Vec::new())
            };
            (shift, after_removed, before_removed)
        };
        if tracking {
            for rr in after_removed {
                d.adjust_text_ranges(t.story, rr, 0);
            }
        } else if t.cell.is_none() && !after_range.is_empty() {
            d.adjust_text_ranges(t.story, after_range.clone(), 0);
        }
        if tracking {
            for rr in before_removed {
                d.adjust_text_ranges(t.story, rr, 0);
            }
        } else if t.cell.is_none() && !before_range.is_empty() {
            d.adjust_text_ranges(t.story, before_range.clone(), 0);
        }
        sel.text = Some(TextSel { anchor: t.anchor.saturating_sub(shift), focus: t.focus.saturating_sub(shift), ..t });
        Ok(())
    })?;
    if !commit.is_empty() {
        insert(s, &json!({"text": commit}))?;
    }
    let st = s.doc()?;
    let (anchor, focus) = st.selection.text.map_or((0, 0), |t| (t.anchor, t.focus));
    let length_after = st.selection.text.and_then(|t| st.doc.text_story(t.story, t.cell)).map_or(0, |story| story.text.len());
    Ok(json!({
        "deletedBefore": [before_range.start, before_range.end],
        "deletedAfter": [after_range.start, after_range.end],
        "lengthBefore": length_before,
        "lengthAfter": length_after,
        "anchor": anchor,
        "focus": focus,
    }))
}

fn smart_quotes(s: &Session, text: &str) -> String {
    if !text.contains(['"', '\'']) {
        return text.to_string();
    }
    let prev = s
        .active()
        .and_then(|st| {
            let t = st.selection.text?;
            let story = st.doc.text_story(t.story, t.cell)?;
            story.text[..t.range().start.min(story.len())].chars().last()
        })
        .unwrap_or(' ');
    // The language at the insertion point picks the quote marks.
    let language = s
        .active()
        .and_then(|st| {
            let t = st.selection.text?;
            let story = st.doc.text_story(t.story, t.cell)?;
            let pos = t.range().start.min(story.len());
            let pi = story.para_at(pos).min(story.paras.len().saturating_sub(1));
            let base = st.doc.styles.resolve_para(story.paras.get(pi)?).1;
            Some(st.doc.styles.resolve_char(&base, story.char_format_at(pos)).language)
        })
        .unwrap_or_default();
    curl_quotes(text, prev, quote_marks(&language))
}

/// `text` with straight quotes turned into `marks` ([double open, double close, single open,
/// single close]), `prev` being the character before it: a quote after a space or an opening
/// bracket or dash opens, any other closes, and an apostrophe inside a word stays one.
pub(crate) fn curl_quotes(text: &str, prev: char, [dq_open, dq_close, sq_open, sq_close]: [char; 4]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = prev;
    for c in text.chars() {
        let open = last.is_whitespace() || matches!(last, '(' | '[' | '{' | '\u{2014}' | '\u{2013}');
        let r = match c {
            '"' => {
                if open {
                    dq_open
                } else {
                    dq_close
                }
            }
            '\'' => {
                if open {
                    sq_open
                } else {
                    // An apostrophe inside a word stays an apostrophe.
                    if last.is_alphanumeric() { '\u{2019}' } else { sq_close }
                }
            }
            c => c,
        };
        out.push(r);
        last = c;
    }
    out
}

/// Typographer's quotes of a language (a name or locale code, see
/// [`designcraft_doc::language_tag`]): [double open, double close, single open, single close].
pub fn quote_marks(language: &str) -> [char; 4] {
    const ENGLISH: [char; 4] = ['\u{201C}', '\u{201D}', '\u{2018}', '\u{2019}'];
    let Some(tag) = designcraft_doc::language_tag(language) else { return ENGLISH };
    // Swiss German, French and Italian use guillemets.
    if tag.ends_with("-CH") {
        return ['\u{00AB}', '\u{00BB}', '\u{2039}', '\u{203A}'];
    }
    match tag {
        "zh-Hans" => return ENGLISH,
        "zh" | "zh-Hant" => return ['\u{300C}', '\u{300D}', '\u{300E}', '\u{300F}'],
        _ => {}
    }
    match designcraft_doc::language_subtag(tag) {
        "de" | "cs" | "sk" | "bg" | "lt" => ['\u{201E}', '\u{201C}', '\u{201A}', '\u{2018}'],
        "fr" | "ru" | "uk" | "no" | "nb" | "nn" | "el" => ['\u{00AB}', '\u{00BB}', '\u{2039}', '\u{203A}'],
        "es" | "it" | "pt" | "ca" => ['\u{00AB}', '\u{00BB}', '\u{201C}', '\u{201D}'],
        "nl" | "pl" | "ro" | "hu" | "hr" => ['\u{201E}', '\u{201D}', '\u{201A}', '\u{2019}'],
        "sv" | "fi" => ['\u{201D}', '\u{201D}', '\u{2019}', '\u{2019}'],
        "da" => ['\u{00BB}', '\u{00AB}', '\u{203A}', '\u{2039}'],
        "ja" => ['\u{300C}', '\u{300D}', '\u{300E}', '\u{300F}'],
        _ => ENGLISH,
    }
}

/// A graphic cell's text is hidden: no edit reaches it.
fn refuse_graphic_cell(s: &Session, id: &str) -> Result<()> {
    let st = s.doc()?;
    if st.selection.text.is_some_and(|t| crate::cmd::table::is_graphic_cell(&st.doc, t.story, t.cell)) {
        return Err(bad(id, crate::cmd::table::GRAPHIC_CELL_HOLDS_NO_TEXT));
    }
    Ok(())
}

pub(crate) fn delete_selection(s: &mut Session) -> Result<Value> {
    refuse_graphic_cell(s, "text.delete")?;
    let st = s.doc()?;
    let tracking = st.doc.settings.track_changes;
    let t = st.selection.text.ok_or_else(|| bad("text.delete", "no text"))?;
    let start = t.range().start;
    let r = st.doc.text_story(t.story, t.cell).map_or(t.range(), |story| keep_table_return(&story.text, t.range()));
    if r.is_empty() {
        // Only a table's return, or nothing, was to go: the caret stays before it and the document is not edited.
        let st = s.doc_mut()?;
        st.selection.text = Some(TextSel { anchor: start, focus: start, ..t });
        st.bump_revision();
        return ok();
    }
    s.edit(|d, sel| {
        let mut removed_ranges = Vec::new();
        if let Some(st) = d.text_story_mut(t.story, t.cell) {
            if tracking && t.cell.is_none() {
                let (_, removed) = crate::cmd::changes::mark_deleted_reporting(st, r.clone());
                removed_ranges = removed;
            } else {
                st.delete(r.clone());
            }
        }
        if t.cell.is_none() {
            if tracking {
                for rr in removed_ranges {
                    d.adjust_text_ranges(t.story, rr, 0);
                }
            } else {
                d.adjust_text_ranges(t.story, r.clone(), 0);
            }
        }
        sel.text = Some(TextSel { anchor: r.start, focus: r.start, ..t });
        ok()
    })
}

pub(super) fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    // With cells selected, Backspace and Delete empty them.
    if s.doc()?.selection.cells.is_some() {
        return crate::cmd::table::clear_cells(s, &json!({}));
    }
    refuse_graphic_cell(s, "text.delete")?;
    let forward = bool_or(p, "forward", false);
    let word = bool_or(p, "word", false);
    let st = s.doc()?;
    let tracking = st.doc.settings.track_changes;
    let t = st.selection.text.ok_or_else(|| bad("text.delete", "no text"))?;
    let text = &st.doc.text_story(t.story, t.cell).ok_or(designcraft_doc::DocError::NoStory(t.story))?.text;
    let r = t.range();
    let r = if !r.is_empty() {
        r
    } else if forward {
        let end = if word { next_word(text, r.start) } else { next_char(text, r.start) };
        r.start..end
    } else {
        let start = if word { prev_word(text, r.start) } else { prev_code_point(text, r.start) };
        start..r.start
    };
    let r = with_break_pair(text, r);
    let kept = keep_table_return(text, r.clone());
    if kept.is_empty() && !r.is_empty() {
        // Only that return was to go: the caret steps over it. The document is not edited, so there is no undo step.
        let pos = if forward && t.range().is_empty() { r.end } else { r.start };
        let st = s.doc_mut()?;
        st.selection.text = Some(TextSel { anchor: pos, focus: pos, ..t });
        st.bump_revision();
        s.typing_format = None;
        return ok();
    }
    let r = kept;
    s.edit(|d, sel| {
        let st = d.text_story_mut(t.story, t.cell).ok_or(designcraft_doc::DocError::NoStory(t.story))?;
        if tracking && t.cell.is_none() {
            // Marked, not removed: the caret steps over the deleted text.
            let (at, removed) = crate::cmd::changes::mark_deleted_reporting(st, r.clone());
            let pos = if forward { at.max(r.end.min(st.len())) } else { r.start.min(at) };
            sel.text = Some(TextSel { anchor: pos, focus: pos, ..t });
            for rr in removed {
                d.adjust_text_ranges(t.story, rr, 0);
            }
            return ok();
        }
        st.delete(r.clone());
        if t.cell.is_none() {
            d.adjust_text_ranges(t.story, r.clone(), 0);
        }
        sel.text = Some(TextSel { anchor: r.start, focus: r.start, ..t });
        ok()
    })
}

/// A break character and the return after it end one paragraph: deleting either deletes both.
fn with_break_pair(text: &str, r: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let Some(del) = text.get(r.clone()) else { return r };
    let mut chars = del.chars();
    match (chars.next(), chars.next()) {
        (Some('\n'), None) => match text.get(..r.start).and_then(|t| t.chars().next_back()) {
            Some(b) if designcraft_doc::is_break_char(b) => r.start.saturating_sub(b.len_utf8())..r.end,
            _ => r,
        },
        (Some(b), None) if designcraft_doc::is_break_char(b) && text.get(r.end..).is_some_and(|t| t.starts_with('\n')) => r.start..r.end + 1,
        _ => r,
    }
}

/// `r` without the return that keeps text out of a table's paragraph: only the table is drawn there, so text joined to
/// it would disappear from the page. An empty paragraph beside the table can still go.
fn keep_table_return(text: &str, r: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let Some(del) = text.get(r.clone()).filter(|t| t.contains('\n')) else { return r };
    // What the deletion would join: the rest of the paragraph before it and of the one after it.
    let head = text.get(..r.start).and_then(|t| t.rsplit('\n').next()).unwrap_or_default();
    let tail = text.get(r.end..).and_then(|t| t.split('\n').next()).unwrap_or_default();
    let table = |t: &str| t.contains(designcraft_doc::TABLE_ANCHOR);
    // Two tables that meet get a paragraph each again (`Story::delete`).
    if head.is_empty() || tail.is_empty() || table(head) == table(tail) {
        return r;
    }
    if table(head) && del.starts_with('\n') {
        r.start + 1..r.end
    } else if del.ends_with('\n') {
        r.start..r.end - 1
    } else {
        r
    }
}

/// Our own filler text (not Adobe's).
pub const PLACEHOLDER: &str = "Ovid ellum quisque arcet velut tempora sint, ne veriora pareant laudemque fieri. Lorem novum strata ponet amicos, \
et tamen uti ferrum caelo tempus mollit. Quisque sinat oppida retro, nec tenuere longas animi semper vias. \
Sic erat, ut nostris ceperunt pectora verbis, mitescunt flamma solidos campos venti. Moventur iam nubes, aequora pontus, \
dum sidera fulgent tacito per inane meatu. Arbore sub magna ludunt pueri, linquunt aurea litora fluctus. \
Iamque tibi rursus ponet nova carmina vates, et longas umbras quaerit sub tegmine fagi. Omnia mutantur, nihil interit.";

pub(super) fn fill_placeholder(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "type.fillWithPlaceholder";
    // Every explicit id is checked before a frame is converted or a story filled (#1809).
    let sid = match story_target(s, p, CMD)? {
        Some(StoryTarget::Story(sid)) => sid,
        target => {
            // The frame the call names, else the selected frame: that order has always decided which
            // story this command fills. A caret names no frame, only the story its text is in.
            let frame = match target {
                Some(StoryTarget::TextlessFrame(fid)) => Some(fid),
                _ => {
                    let st = s.doc()?;
                    st.selection.items.first().copied().or_else(|| st.selection.text.and_then(|t| t.frame))
                }
            };
            if let Some(f) = frame
                && s.doc()?.doc.item(f).and_then(|i| i.text_frame()).is_none()
            {
                s.execute("object.content", &json!({"ids": [f.0], "type": "text"}))?;
            }
            story_of(s, p).ok_or_else(|| bad(CMD, "select a text frame"))?
        }
    };
    // Fill until overset with paragraphs of two to five sentences, as InDesign's placeholder text
    // comes (so a paragraph can be styled on its own).
    const SENTENCES_PER_PARAGRAPH: [usize; 7] = [2, 2, 3, 3, 5, 2, 4];
    let mut text = String::new();
    let sentences: Vec<&str> = PLACEHOLDER.split_inclusive(". ").map(str::trim_end).collect();
    let doc = s.doc()?.doc.clone();
    let mut d2 = (*doc).clone();
    let (mut paragraph, mut in_paragraph) = (0, 0);
    for i in 0..400 {
        text.push_str(sentences[i % sentences.len()]);
        in_paragraph += 1;
        if in_paragraph >= SENTENCES_PER_PARAGRAPH[paragraph % SENTENCES_PER_PARAGRAPH.len()] {
            text.push('\n');
            (paragraph, in_paragraph) = (paragraph + 1, 0);
        } else {
            text.push(' ');
        }
        if i % 3 == 2 {
            d2.set_story_text(sid, &text)?;
            let cs = compose::compose_story(&d2, sid, &compose::ComposeOptions::default());
            if cs.is_overset() {
                // Trim to the last sentence that fits.
                let cut = cs.overset_at.unwrap_or(text.len()).min(text.len());
                let keep = text.get(..cut).and_then(|t| t.rfind('.')).map(|k| k + 1).unwrap_or(cut);
                text.truncate(keep);
                break;
            }
        }
    }
    s.edit(|d, _| {
        d.set_story_text(sid, text.trim_end())?;
        ok()
    })
}

/// The case-changed text of `src`, char by char (a char may map to several, e.g. ß → SS).
pub(crate) fn case_map(src: &str, case: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(src.len());
    let mut prev = ' ';
    let mut sentence_start = true;
    for c in src.chars() {
        let word_start = !(prev.is_alphanumeric() || matches!(prev, '\'' | '\u{2019}'));
        let up = |c: char| c.to_uppercase().collect::<String>();
        let low = |c: char| c.to_lowercase().collect::<String>();
        // Title and sentence case capitalize only scripts with initial capitals (not Georgian).
        let cap = |c: char| if designcraft_doc::capitalizes(c) { up(c) } else { low(c) };
        let m = match case {
            "upper" => up(c),
            "lower" => low(c),
            "title" => {
                if word_start {
                    cap(c)
                } else {
                    low(c)
                }
            }
            _ => {
                if sentence_start && c.is_alphanumeric() {
                    cap(c)
                } else {
                    low(c)
                }
            }
        };
        if c.is_alphanumeric() {
            sentence_start = false;
        } else if matches!(c, '.' | '!' | '?' | '\n' | '\u{2028}') {
            sentence_start = true;
        }
        out.push(m);
        prev = c;
    }
    out
}

pub(super) fn change_case(s: &mut Session, p: &Value) -> Result<Value> {
    let case = str_param(p, "case").unwrap_or("upper").to_string();
    if !matches!(case.as_str(), "upper" | "lower" | "title" | "sentence") {
        return Err(bad("type.changeCase", format!("unknown case `{case}`")));
    }
    let targets = format_targets(s);
    s.edit(|d, sel| {
        for t in &targets {
            let (delta, r, changes) = {
                let Some(st) = d.text_story_mut(t.story, t.cell) else { continue };
                let r = t.range.start.min(st.len())..t.range.end.min(st.len());
                let mapped = case_map(st.slice(r.clone()), &case);
                // Replace run by run (from the end) so every run keeps its formatting.
                let segs: Vec<std::ops::Range<usize>> =
                    st.runs().map(|(rr, _)| rr.start.max(r.start)..rr.end.min(r.end)).filter(|x| x.start < x.end).collect();
                let starts: Vec<usize> = st.slice(r.clone()).char_indices().map(|(i, _)| r.start + i).collect();
                let mut delta: isize = 0;
                let mut changes = Vec::new();
                for seg in segs.iter().rev() {
                    let old = st.slice(seg.clone()).to_string();
                    // The characters in this run: `starts` is sorted, so a search finds the slice.
                    let (from, to) = (starts.partition_point(|b| *b < seg.start), starts.partition_point(|b| *b < seg.end));
                    let new: String = mapped.get(from..to).unwrap_or_default().iter().map(String::as_str).collect();
                    if new != old {
                        delta += new.len() as isize - old.len() as isize;
                        st.replace(seg.clone(), &new);
                        // Per-character changes (back to front), so ranges inside the run keep their boundaries.
                        for i in (from..to.min(mapped.len())).rev() {
                            let (b, m) = (&starts[i], &mapped[i]);
                            let ce = starts.get(i + 1).copied().unwrap_or(r.end);
                            if m.len() != ce - b {
                                changes.push((*b..ce, m.len()));
                            }
                        }
                    }
                }
                (delta, r, changes)
            };
            if t.cell.is_none() {
                for (range, new_len) in changes {
                    d.adjust_text_ranges(t.story, range, new_len);
                }
            }
            if let Some(ts) = sel.text.as_mut().filter(|ts| ts.story == t.story && ts.cell == t.cell && !ts.is_caret()) {
                let end = (r.end as isize + delta).max(r.start as isize) as usize;
                if ts.anchor <= ts.focus {
                    ts.focus = end;
                } else {
                    ts.anchor = end;
                }
            }
        }
        Ok(Value::Null)
    })
}

#[cfg(test)]
mod autocorrect_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn autocorrect_fixes_the_word_before_a_space() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": ""})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        let text = |s: &Session| s.doc().unwrap().doc.stories[&sid].text.clone();
        // Off by default.
        for c in ["t", "e", "h", " "] {
            s.execute("text.insert", &json!({"text": c})).unwrap();
        }
        assert_eq!(text(&s), "teh ");
        s.execute("prefs.set", &json!({"autocorrect": true})).unwrap();
        for c in ["T", "e", "h", " ", "c", "a", "t", "."] {
            s.execute("text.insert", &json!({"text": c})).unwrap();
        }
        assert_eq!(text(&s), "teh The cat.");
        // The caret ends after the inserted punctuation.
        assert_eq!(s.doc().unwrap().selection.text.unwrap().focus, "teh The cat.".len());
    }
}

#[cfg(test)]
mod break_tests {
    use serde_json::json;

    use crate::Session;

    /// Type › Insert Break Character: the break ends its paragraph, the caret starts the next one.
    #[test]
    fn inserted_break_ends_its_paragraph() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "OneTwo\nThree"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let story = |s: &Session| s.doc().unwrap().doc.stories[&sid].clone();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 3, "focus": 3})).unwrap();
        s.execute("text.insert", &json!({"text": "\u{e011}", "raw": true})).unwrap();
        assert_eq!(story(&s).text, "One\u{e011}\nTwo\nThree");
        assert_eq!(s.doc().unwrap().selection.text.unwrap().focus, "One\u{e011}\n".len());
        // At the end of a paragraph the break takes the place of its return.
        let at = story(&s).text.find("\nThree").unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at})).unwrap();
        s.execute("text.insert", &json!({"text": "\u{e002}", "raw": true})).unwrap();
        let st = story(&s);
        assert_eq!(st.text, "One\u{e011}\nTwo\u{e002}\nThree");
        assert_eq!(st.paras.len(), 3);
        st.check().unwrap();
        // Typing after the break goes to the next paragraph; deleting the break or its return
        // removes both.
        let at = "One\u{e011}".len();
        s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at})).unwrap();
        s.execute("text.insert", &json!({"text": "x"})).unwrap();
        assert_eq!(story(&s).text, "One\u{e011}\nxTwo\u{e002}\nThree");
        s.execute("text.select", &json!({"story": sid.0, "anchor": at + 1, "focus": at + 1})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        assert_eq!(story(&s).text, "OnexTwo\u{e002}\nThree");
        s.execute("text.select", &json!({"story": sid.0, "anchor": "OnexTwo".len(), "focus": "OnexTwo".len()})).unwrap();
        s.execute("text.delete", &json!({"forward": true})).unwrap();
        assert_eq!(story(&s).text, "OnexTwoThree");
    }
}

#[cfg(test)]
mod language_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn language_sets_quotes_spelling_and_hyphenation() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": ""})).unwrap();
        let sid = r["story"].as_u64().unwrap();
        s.execute("type.char", &json!({"attrs": {"language": "German: 2006 Reform"}})).unwrap();
        s.execute("text.insert", &json!({"text": "\"Wort\" ist's"})).unwrap();
        let text = s.doc().unwrap().doc.stories[&designcraft_doc::StoryId(sid)].text.clone();
        assert_eq!(text, "\u{201E}Wort\u{201C} ist\u{2019}s");
        // German words aren't English misspellings.
        let st = s.execute("spelling.check", &json!({"story": sid})).unwrap();
        assert!(st.as_array().unwrap().is_empty(), "{st}");
    }

    #[test]
    fn cjk_languages_have_their_quotes_and_no_english_rules() {
        use super::quote_marks;
        assert_eq!(quote_marks("Chinese: Simplified"), ['\u{201C}', '\u{201D}', '\u{2018}', '\u{2019}']);
        assert_eq!(quote_marks("Chinese: Traditional"), ['\u{300C}', '\u{300D}', '\u{300E}', '\u{300F}']);
        assert_eq!(quote_marks("Chinese"), ['\u{300C}', '\u{300D}', '\u{300E}', '\u{300F}']);
        assert_eq!(quote_marks("Japanese"), ['\u{300C}', '\u{300D}', '\u{300E}', '\u{300F}']);
        // Other spellings of the language names take the same quotes.
        assert_eq!(quote_marks("Simplified Chinese"), ['\u{201C}', '\u{201D}', '\u{2018}', '\u{2019}']);
        assert_eq!(quote_marks("zh_CN"), ['\u{201C}', '\u{201D}', '\u{2018}', '\u{2019}']);
        assert_eq!(quote_marks("Chinese (Traditional)"), ['\u{300C}', '\u{300D}', '\u{300E}', '\u{300F}']);
        assert_eq!(quote_marks("zh-TW"), ['\u{300C}', '\u{300D}', '\u{300E}', '\u{300F}']);
        assert_eq!(quote_marks("ja_JP"), ['\u{300C}', '\u{300D}', '\u{300E}', '\u{300F}']);
        for l in ["Japanese", "Korean", "Chinese", "Chinese: Simplified", "Chinese: Traditional"] {
            assert!(!designcraft_compose::is_english(l), "{l}: no English hyphenation or spelling");
        }
    }

    #[test]
    fn locale_coded_languages_take_their_quotes_and_rules() {
        use super::quote_marks;
        const GERMAN: [char; 4] = ['\u{201E}', '\u{201C}', '\u{201A}', '\u{2018}'];
        const DUTCH: [char; 4] = ['\u{201E}', '\u{201D}', '\u{201A}', '\u{2019}'];
        const GUILLEMETS: [char; 4] = ['\u{00AB}', '\u{00BB}', '\u{2039}', '\u{203A}'];
        const SPANISH: [char; 4] = ['\u{00AB}', '\u{00BB}', '\u{201C}', '\u{201D}'];
        const ENGLISH: [char; 4] = ['\u{201C}', '\u{201D}', '\u{2018}', '\u{2019}'];
        const CORNERS: [char; 4] = ['\u{300C}', '\u{300D}', '\u{300E}', '\u{300F}'];
        for (language, quotes, english) in [
            ("de_DE_2006", GERMAN, false),
            ("German: 2006 Reform", GERMAN, false),
            ("de_CH_2006", GUILLEMETS, false),
            ("German: Swiss 2006 Reform", GUILLEMETS, false),
            ("nl_NL_2005", DUTCH, false),
            ("Dutch: 2005 Reform", DUTCH, false),
            ("English: USA", ENGLISH, true),
            ("English: UK", ENGLISH, true),
            ("en_GB", ENGLISH, true),
            ("Spanish: Castilian", SPANISH, false),
            ("es_ES", SPANISH, false),
            ("French", GUILLEMETS, false),
            ("fr_FR", GUILLEMETS, false),
            ("nb_NO", GUILLEMETS, false),
            ("ja_JP", CORNERS, false),
            ("Esperanto", ENGLISH, false),
            ("[No Language]", ENGLISH, false),
        ] {
            assert_eq!(quote_marks(language), quotes, "{language}");
            assert_eq!(designcraft_compose::is_english(language), english, "{language}");
        }
    }

    #[test]
    fn idml_language_names_keep_their_spelling_and_pick_the_language() {
        use std::io::Read;
        // A stand-in for Songti SC (first in the Simplified Chinese chain; the real one when installed).
        designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with("Songti SC", &['直']).unwrap());
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": "直"})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 3})).unwrap();
        s.execute("type.char", &json!({"attrs": {"language": "Simplified Chinese"}})).unwrap();
        let idml = designcraft_idml::export_idml(&s.doc().unwrap().doc);
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(idml.clone())).unwrap();
        let stories: String = (0..z.len())
            .map(|i| {
                let mut f = z.by_index(i).unwrap();
                let mut x = String::new();
                if f.name().unwrap().starts_with("Stories/") {
                    f.read_to_string(&mut x).unwrap();
                }
                x
            })
            .collect();
        assert!(stories.contains(r#"AppliedLanguage="$ID/Simplified Chinese""#), "{stories}");
        // The name comes back as written and sets the text as Simplified Chinese.
        let mut back = designcraft_idml::import_idml(&idml).unwrap();
        back.settings.glyph_fallback = true;
        let st = back.stories.values().find(|st| st.text.contains('直')).unwrap();
        let (_, base) = back.styles.resolve_para(&st.paras[0]);
        assert_eq!(back.styles.resolve_char(&base, st.char_format_at(0)).language, "Simplified Chinese");
        let cs = designcraft_compose::compose_story(&back, st.id, &Default::default());
        let face = cs.frames[0].lines[0].glyphs.iter().find(|g| g.byte == 0).unwrap().face;
        assert_eq!(face.family, "Songti SC");
    }
}

#[cfg(test)]
mod arabic_tests {
    use super::*;
    #[test]
    fn arabic_story_direction_command_validates_and_supports_undo() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [0, 0, 300, 200], "content": "text", "text": "abc"})).unwrap();
        let sid = StoryId(r["story"].as_u64().unwrap());
        let before = s.cache.get(&s.doc().unwrap().doc, sid, None);
        s.execute("story.setDirection", &json!({"story": sid.0, "direction": "rightToLeft"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().direction, designcraft_doc::TextDirection::RightToLeft);
        let after = s.cache.get(&s.doc().unwrap().doc, sid, None);
        assert!(!std::sync::Arc::ptr_eq(&before, &after));
        assert!(s.execute("story.setDirection", &json!({"story": sid.0, "direction": "unknown"})).is_err());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().direction, designcraft_doc::TextDirection::LeftToRight);
    }

    #[test]
    fn story_set_direction_updates_all_selected_stories_without_explicit_target() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r1 = s.execute("frame.create", &json!({"rect": [0, 0, 100, 100], "content": "text", "text": "a"})).unwrap();
        let r2 = s.execute("frame.create", &json!({"rect": [120, 0, 220, 100], "content": "text", "text": "b"})).unwrap();
        let (f1, s1) = (r1["id"].as_u64().unwrap(), StoryId(r1["story"].as_u64().unwrap()));
        let (f2, s2) = (r2["id"].as_u64().unwrap(), StoryId(r2["story"].as_u64().unwrap()));
        s.execute("selection.set", &json!({"ids": [f1, f2]})).unwrap();
        s.execute("story.setDirection", &json!({"direction": "rightToLeft"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(s1).unwrap().direction, designcraft_doc::TextDirection::RightToLeft);
        assert_eq!(s.doc().unwrap().doc.story(s2).unwrap().direction, designcraft_doc::TextDirection::RightToLeft);

        // Explicit story target updates only that story.
        s.execute("story.setDirection", &json!({"story": s1.0, "direction": "leftToRight"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(s1).unwrap().direction, designcraft_doc::TextDirection::LeftToRight);
        assert_eq!(s.doc().unwrap().doc.story(s2).unwrap().direction, designcraft_doc::TextDirection::RightToLeft);
    }

    #[test]
    fn story_set_direction_to_the_current_direction_adds_no_undo_step() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [0, 0, 100, 100], "content": "text", "text": "a"})).unwrap();
        s.execute("selection.set", &json!({"ids": [r["id"].as_u64().unwrap()]})).unwrap();
        let steps = s.doc().unwrap().history.undo.len();
        s.execute("story.setDirection", &json!({"direction": "leftToRight"})).unwrap();
        assert_eq!(s.doc().unwrap().history.undo.len(), steps);
        s.execute("story.setDirection", &json!({"direction": "rightToLeft"})).unwrap();
        assert_eq!(s.doc().unwrap().history.undo.len(), steps + 1);
    }
}

#[cfg(test)]
mod korean_breaks_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn korean_character_breaks_are_a_paragraph_attribute() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "한국어 문장"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("type.para", &json!({"attrs": {"koreanCharBreaks": true}})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().paras[0].para.korean_char_breaks, Some(true));
        s.execute("style.paragraph.create", &json!({"name": "Korean", "para": {"koreanCharBreaks": true}})).unwrap();
        assert_eq!(s.doc().unwrap().doc.styles.para("Korean").unwrap().para.korean_char_breaks, Some(true));
    }
}

#[cfg(test)]
mod reserve_tests {
    use super::*;

    #[test]
    fn failed_reservation_rolls_back_the_edit_even_after_local_text_was_removed() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let result = s.execute("frame.create", &json!({"rect":[36,36,300,300],"content":"text","text":"Keep this text."})).unwrap();
        let sid = StoryId(result["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story":sid.0,"anchor":1,"focus":4})).unwrap();
        let before = s.doc().unwrap().clone();
        assert!(before.selection.text.is_some_and(|t| !t.range().is_empty()));
        let journal = s.journal.clone();
        let error = s
            .edit(|d, sel| {
                let st = d.story_mut(sid).unwrap();
                st.format_chars(5..9, |f| f.over.change = Some(designcraft_doc::ChangeMark::Inserted));
                let at = crate::cmd::changes::mark_deleted(st, 0..9);
                assert_eq!(at, 5);
                assert_eq!(st.text, "Keep  text.");
                assert_eq!(st.format_after(0).over.change, Some(designcraft_doc::ChangeMark::Deleted));
                sel.text = None;
                reserve_command_text(st, usize::MAX)?;
                ok()
            })
            .unwrap_err();
        assert!(error.to_string().contains("could not reserve text insertion"));
        let after = s.doc().unwrap();
        assert!(std::sync::Arc::ptr_eq(&after.doc, &before.doc));
        assert_eq!(after.selection, before.selection);
        assert_eq!(after.revision, before.revision);
        assert_eq!(after.history.undo.len(), before.history.undo.len());
        assert_eq!(after.history.redo.len(), before.history.redo.len());
        assert_eq!(s.journal, journal);
    }
}

#[cfg(test)]
mod placeholder_tests {
    use serde_json::json;

    use crate::Session;

    /// Fill with Placeholder Text gives paragraphs of a few sentences, as InDesign's does (it was one
    /// paragraph, and the filler ran sentences together: "interit.Ovid").
    #[test]
    fn placeholder_text_comes_in_paragraphs() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 736], "content": "text", "text": ""})).unwrap();
        s.execute("type.fillWithPlaceholder", &json!({"frame": r["id"]})).unwrap();
        let st = s.execute("story.get", &json!({"story": r["story"]})).unwrap();
        let text = st["text"].as_str().unwrap();
        let paragraphs: Vec<&str> = text.split('\n').collect();
        assert!(paragraphs.len() >= 4, "{} paragraphs", paragraphs.len());
        for p in &paragraphs {
            assert!(p.ends_with('.') && !p.starts_with(' '), "a paragraph of whole sentences: {p:?}");
        }
        assert!(!text.contains(".O") && !text.contains(".L"), "sentences are spaced: {text}");
        assert!(st["overset"].is_null(), "nothing overset: {}", st["overset"]);
        assert!(text.len() > 1500, "the frame is filled: {}", text.len());
    }
}

#[cfg(test)]
mod note_reference_tests {
    use designcraft_doc::{Position, StoryId};
    use serde_json::json;

    use crate::Session;

    /// A story "Alpha beta." with a footnote or endnote (`insert`) after "Alpha"; returns the session and the story.
    fn with_note(insert: &str) -> (Session, StoryId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Alpha beta."})).unwrap();
        let sid = StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 5, "focus": 5})).unwrap();
        s.execute(insert, &json!({"text": "Note."})).unwrap();
        (s, sid)
    }

    const NOTES: [(&str, char); 2] = [("footnote.insert", designcraft_doc::FOOTNOTE_REF), ("endnote.insert", designcraft_doc::ENDNOTE_REF)];

    fn text(s: &Session, sid: StoryId) -> String {
        s.doc().unwrap().doc.stories[&sid].text.clone()
    }

    /// The position of the last character of the first `what` in the story.
    fn position(s: &Session, sid: StoryId, what: &str) -> Position {
        let st = &s.doc().unwrap().doc.stories[&sid];
        let at = st.text.find(what).unwrap_or_else(|| panic!("no {what:?} in {:?}", st.text));
        st.format_after(at + what.len() - 1).over.position.unwrap_or_default()
    }

    fn type_at(s: &mut Session, sid: StoryId, at: usize, what: &str) {
        s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at})).unwrap();
        s.execute("text.insert", &json!({"text": what, "raw": true})).unwrap();
    }

    fn after_ref(s: &Session, sid: StoryId, mark: char) -> usize {
        text(s, sid).find(mark).unwrap() + mark.len_utf8()
    }

    /// The first word typed directly after a footnote's or endnote's reference (the comma between references) is raised
    /// like the reference, and stays raised as that word goes on; typed after the space that follows, or before the
    /// reference, text is not. A position chosen for the typing wins. The reference's character style is not taken.
    #[test]
    fn text_typed_directly_after_a_note_reference_is_raised_like_it() {
        for (insert, mark) in NOTES {
            let (mut s, sid) = with_note(insert);
            let at = after_ref(&s, sid, mark);
            type_at(&mut s, sid, at, ",");
            s.execute("text.insert", &json!({"text": "ab", "raw": true})).unwrap();
            assert_eq!(position(&s, sid, ","), Position::Superscript, "{insert}: the comma");
            assert_eq!(position(&s, sid, ",ab"), Position::Superscript, "{insert}: the word goes on raised");
            let after_space = text(&s, sid).find(" beta").unwrap() + 1;
            type_at(&mut s, sid, after_space, "Q");
            assert_eq!(position(&s, sid, "Q"), Position::Normal, "{insert}: after the space");
            let before_ref = text(&s, sid).find(mark).unwrap();
            type_at(&mut s, sid, before_ref, "Z");
            assert_eq!(position(&s, sid, "Z"), Position::Normal, "{insert}: before the reference");
            let at = after_ref(&s, sid, mark);
            s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at})).unwrap();
            s.execute("type.char", &json!({"position": "subscript"})).unwrap();
            s.execute("text.insert", &json!({"text": "S", "raw": true})).unwrap();
            assert_eq!(position(&s, sid, "S"), Position::Subscript, "{insert}: the chosen position");
            s.execute("style.character.create", &json!({"name": "Sub", "chars": {"position": "subscript"}})).unwrap();
            let at = after_ref(&s, sid, mark);
            s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at})).unwrap();
            s.execute("style.character.apply", &json!({"name": "Sub", "clearOverrides": true})).unwrap();
            s.execute("text.insert", &json!({"text": "T", "raw": true})).unwrap();
            let st = &s.doc().unwrap().doc.stories[&sid];
            let f = st.format_after(st.text.find('T').unwrap());
            assert_eq!((f.style.as_str(), f.over.position), ("Sub", None), "{insert}: a style's position is not overridden");
            let st = &s.doc().unwrap().doc.stories[&sid];
            assert_eq!(st.format_after(st.text.find(',').unwrap()).style, st.format_after(0).style, "{insert}: no reference style");
        }
    }

    /// A space or a return ends the raised typing: the sentence going on after a reference, the paragraph after a return,
    /// and text after the raised comma are not raised, whether typed a character at a time or inserted at once.
    #[test]
    fn a_space_or_return_after_a_note_reference_ends_the_raised_typing() {
        for (insert, mark) in NOTES {
            // The sentence going on, typed a character at a time, straight after the reference.
            let (mut s, sid) = with_note(insert);
            let at = after_ref(&s, sid, mark);
            s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at})).unwrap();
            for c in [" ", "a", "n", "d"] {
                s.execute("text.insert", &json!({"text": c, "raw": true})).unwrap();
            }
            assert_eq!(position(&s, sid, " and"), Position::Normal, "{insert}: the sentence going on");
            // A return straight after the reference, and the paragraph after it.
            let (mut s, sid) = with_note(insert);
            let at = after_ref(&s, sid, mark);
            type_at(&mut s, sid, at, "\n");
            s.execute("text.insert", &json!({"text": "Next", "raw": true})).unwrap();
            assert_eq!(position(&s, sid, "\nNext"), Position::Normal, "{insert}: the next paragraph");
            // After the raised comma: a space, and what follows it.
            let (mut s, sid) = with_note(insert);
            let at = after_ref(&s, sid, mark);
            type_at(&mut s, sid, at, ",");
            for c in [" ", "m", "o"] {
                s.execute("text.insert", &json!({"text": c, "raw": true})).unwrap();
            }
            assert_eq!(position(&s, sid, ","), Position::Superscript, "{insert}: the comma");
            assert_eq!(position(&s, sid, ", "), Position::Normal, "{insert}: the space after the comma");
            assert_eq!(position(&s, sid, ", mo"), Position::Normal, "{insert}: and what follows");
            // Inserted at once (a paste): only the first word is raised.
            let (mut s, sid) = with_note(insert);
            let at = after_ref(&s, sid, mark);
            type_at(&mut s, sid, at, ", and more");
            assert_eq!(position(&s, sid, ","), Position::Superscript, "{insert}: the first word");
            assert_eq!(position(&s, sid, ", and more"), Position::Normal, "{insert}: the rest");
        }
    }

    /// A position chosen for typing after a reference goes on through what is typed next, past a space too, whether
    /// or not it is the position the reference gives.
    #[test]
    fn a_position_chosen_after_a_note_reference_goes_on_through_later_typing() {
        for (insert, mark) in NOTES {
            for tracking in [false, true] {
                for (name, chosen) in [("subscript", Position::Subscript), ("superscript", Position::Superscript)] {
                    let (mut s, sid) = with_note(insert);
                    s.execute("changes.track", &json!({"on": tracking})).unwrap();
                    let at = after_ref(&s, sid, mark);
                    s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at})).unwrap();
                    s.execute("type.char", &json!({"position": name})).unwrap();
                    for c in ["S", "T", "U", " ", "V"] {
                        s.execute("text.insert", &json!({"text": c, "raw": true})).unwrap();
                    }
                    for what in ["S", "ST", "STU", "STU ", "STU V"] {
                        assert_eq!(position(&s, sid, what), chosen, "{insert}, tracking {tracking}: {what:?}");
                    }
                }
            }
        }
    }

    /// With Track Changes on, replacing the character after a reference with a comma raises the comma, as an ordinary
    /// replacement does: the character replaced, kept as deleted text, is not what the comma follows.
    #[test]
    fn a_tracked_replacement_after_a_note_reference_is_raised() {
        for (insert, mark) in NOTES {
            let (mut s, sid) = with_note(insert);
            // The space after the reference, a normal character, is what is replaced.
            let at = after_ref(&s, sid, mark);
            assert_eq!(position(&s, sid, &format!("{mark} ")), Position::Normal);
            s.execute("changes.track", &json!({"on": true})).unwrap();
            s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at + 1})).unwrap();
            s.execute("text.insert", &json!({"text": ",", "raw": true})).unwrap();
            assert_eq!(position(&s, sid, ","), Position::Superscript, "{insert}: the tracked comma");
        }
    }
}

#[cfg(test)]
mod table_return_tests {
    use serde_json::json;

    use crate::Session;

    /// Backspace and Delete at the returns around a table keep the text beside it in its own paragraph.
    #[test]
    fn deleting_keeps_text_out_of_a_tables_paragraph() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"primaryTextFrame": true})).unwrap();
        let sid = s.doc().unwrap().doc.settings.primary_story.unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("text.insert", &json!({"text": "ABCDEFGH IJ"})).unwrap();
        // An empty threaded frame: Smart Text Reflow looks for a page to remove after an edit.
        let first = s.doc().unwrap().doc.stories[&sid].frames[0];
        s.execute("text.thread", &json!({"from": first.0, "rect": [72, 72, 400, 200]})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 2, "focus": 2})).unwrap();
        s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
        let text = |s: &Session| s.doc().unwrap().doc.stories[&sid].text.clone();
        let caret = |s: &Session| s.doc().unwrap().selection.text.unwrap().focus;
        let before = text(&s);
        let table = before.find(designcraft_doc::TABLE_ANCHOR).unwrap();
        let after = before.find("CDEFGH").unwrap();
        for tracking in [true, false] {
            s.execute("changes.track", &json!({"on": tracking})).unwrap();
            // The start of the paragraph after the table, then of the table's own.
            for start in [after, table] {
                s.execute("text.select", &json!({"story": sid.0, "anchor": start, "focus": start})).unwrap();
                let doc = s.doc().unwrap().doc.clone();
                s.execute("text.delete", &json!({})).unwrap();
                assert_eq!((text(&s), caret(&s)), (before.clone(), start - 1));
                s.execute("text.delete", &json!({"forward": true})).unwrap();
                assert_eq!((text(&s), caret(&s)), (before.clone(), start));
                // Stepping over the return is no edit: nothing to save or undo, and redo stays.
                assert!(std::sync::Arc::ptr_eq(&doc, &s.doc().unwrap().doc));
            }
        }
        // An empty paragraph after the table still goes.
        s.execute("text.select", &json!({"story": sid.0, "anchor": after, "focus": after})).unwrap();
        s.execute("text.insert", &json!({"text": "\n"})).unwrap();
        assert_ne!(text(&s), before);
        s.execute("text.select", &json!({"story": sid.0, "anchor": after, "focus": after})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        assert_eq!(text(&s), before);
        // Deleting a word past the return takes the word and leaves the return.
        s.execute("text.select", &json!({"story": sid.0, "anchor": after - 1, "focus": after - 1})).unwrap();
        s.execute("text.delete", &json!({"forward": true, "word": true})).unwrap();
        assert_eq!(text(&s), before.replace("CDEFGH", ""));
    }

    /// Cut and Edit › Clear of a selection over a table's return keep that return.
    #[test]
    fn cut_and_clear_keep_text_out_of_a_tables_paragraph() {
        for id in ["edit.cut", "edit.clear"] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"primaryTextFrame": true})).unwrap();
            let sid = s.doc().unwrap().doc.settings.primary_story.unwrap();
            let story = json!(sid.0);
            s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
            s.execute("text.insert", &json!({"text": "ABCDEF"})).unwrap();
            // An empty threaded frame: Smart Text Reflow looks for a page to remove after an edit.
            let first = s.doc().unwrap().doc.stories[&sid].frames[0];
            s.execute("text.thread", &json!({"from": first.0, "rect": [72, 72, 400, 200]})).unwrap();
            s.execute("text.select", &json!({"story": story, "anchor": 2, "focus": 2})).unwrap();
            s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
            let text = |s: &Session| s.doc().unwrap().doc.stories[&sid].text.clone();
            let before = text(&s);
            let after = before.find("CDEF").unwrap();
            let table = before.find(designcraft_doc::TABLE_ANCHOR).unwrap();
            for tracking in [true, false] {
                s.execute("changes.track", &json!({"on": tracking})).unwrap();
                // Only the return after the table, or the one before it: no edit.
                for r in [after - 1..after, table - 1..table] {
                    s.execute("text.select", &json!({"story": story, "anchor": r.start, "focus": r.end})).unwrap();
                    let doc = s.doc().unwrap().doc.clone();
                    s.execute(id, &json!({})).unwrap();
                    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc().unwrap().doc), "{id}, tracking {tracking}");
                    let t = s.doc().unwrap().selection.text.unwrap();
                    assert_eq!((t.anchor, t.focus), (r.start, r.start));
                }
                // Clear with only a caret is no edit either.
                if id == "edit.clear" {
                    s.execute("text.select", &json!({"story": story, "anchor": after, "focus": after})).unwrap();
                    let doc = s.doc().unwrap().doc.clone();
                    s.execute(id, &json!({})).unwrap();
                    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc().unwrap().doc), "{id}, tracking {tracking}");
                }
                // The return and the text after it: only the text goes.
                s.execute("text.select", &json!({"story": story, "anchor": after - 1, "focus": after + 2})).unwrap();
                s.execute(id, &json!({})).unwrap();
                if tracking {
                    s.execute("changes.acceptAll", &json!({})).unwrap();
                }
                assert_eq!(text(&s), before.replace("CD", ""), "{id}, tracking {tracking}");
                s.execute("edit.undo", &json!({})).unwrap();
                if tracking {
                    s.execute("edit.undo", &json!({})).unwrap();
                }
                assert_eq!(text(&s), before);
            }
        }
    }
}
