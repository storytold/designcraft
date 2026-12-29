//! Window › Type & Tables › Conditional Text: conditions, applying them to text, showing and
//! hiding them.

use std::sync::Arc;

use designcraft_doc::{CharFormat, Condition, Document, ParaFormat, Story, Styles};
use serde_json::{Value, json};

use super::text::rename_typing_condition;
use super::{CommandSpec, bad, cmd, has_doc, has_text, ok, str_param};

/// Indicator colours given to new conditions in turn (light, like the Layers panel's).
const COLORS: [[u8; 3]; 6] = [[79, 153, 255], [255, 79, 79], [79, 255, 79], [255, 179, 79], [179, 79, 255], [79, 230, 230]];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "condition.list", "Conditions", [], None, "{} → [{name, color, visible}]", has_doc, |s, _| {
            Ok(serde_json::to_value(&s.doc()?.doc.conditions).unwrap_or_default())
        }),
        cmd!(
            "condition.new",
            "New Condition…",
            ["Window", "Type & Tables", "Conditional Text"],
            None,
            "{name, color?: [r, g, b], visible?} → {name}",
            has_doc,
            |s, p| {
                let name =
                    str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad("condition.new", "`name` required"))?.to_string();
                let color = color_param(p);
                let visible = p.get("visible").and_then(Value::as_bool).unwrap_or(true);
                s.edit(|d, _| {
                    if d.conditions.iter().any(|c| c.name == name) {
                        return Err(bad("condition.new", format!("a condition named `{name}` exists")));
                    }
                    let color = color.unwrap_or(COLORS[d.conditions.len() % COLORS.len()]);
                    d.conditions.push(Condition { name: name.clone(), color, visible });
                    Ok(json!({"name": name}))
                })
            }
        ),
        cmd!("condition.options", "Condition Options…", [], None, "{name, to?: new name, color?: [r, g, b], visible?: bool}", has_doc, |s, p| {
            let name = str_param(p, "name").unwrap_or("").to_string();
            let to = str_param(p, "to").map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
            let color = color_param(p);
            let visible = p.get("visible").and_then(Value::as_bool);
            let to = to.filter(|t| *t != name);
            let done = s.edit(|d, _| {
                if let Some(t) = &to
                    && d.conditions.iter().any(|c| c.name == *t)
                {
                    return Err(bad("condition.options", format!("a condition named `{t}` exists")));
                }
                let c = d.conditions.iter_mut().find(|c| c.name == name).ok_or_else(|| bad("condition.options", format!("no condition `{name}`")))?;
                if let Some(v) = color {
                    c.color = v;
                }
                if let Some(v) = visible {
                    c.visible = v;
                }
                if let Some(t) = &to {
                    c.name = t.clone();
                    rename_everywhere(d, &name, Some(t));
                }
                ok()
            })?;
            if let Some(t) = &to {
                rename_typing_condition(s, &name, Some(t));
            }
            Ok(done)
        }),
        cmd!("condition.delete", "Delete Condition", [], None, "{name} — the text it was applied to stays (shown)", has_doc, |s, p| {
            let name = str_param(p, "name").unwrap_or("").to_string();
            let done = s.edit(|d, _| {
                let n = d.conditions.len();
                d.conditions.retain(|c| c.name != name);
                if d.conditions.len() == n {
                    return Err(bad("condition.delete", format!("no condition `{name}`")));
                }
                rename_everywhere(d, &name, None);
                ok()
            })?;
            rename_typing_condition(s, &name, None);
            Ok(done)
        }),
        cmd!(
            "condition.apply",
            "Apply Condition",
            [],
            None,
            "{name, on?: bool (default true), only?: bool (remove the others)} — to the selected text; `name: null` with `only` removes all",
            has_text,
            |s, p| {
                let name = str_param(p, "name").map(str::to_string);
                let on = p.get("on").and_then(Value::as_bool).unwrap_or(true);
                let only = p.get("only").and_then(Value::as_bool).unwrap_or(false);
                if let Some(n) = &name
                    && !s.doc()?.doc.conditions.iter().any(|c| c.name == *n)
                {
                    return Err(bad("condition.apply", format!("no condition `{n}`")));
                }
                let targets = super::text::format_targets(s);
                s.edit(|d, _| {
                    for t in &targets {
                        let Some(st) = d.text_story_mut(t.story, t.cell) else { continue };
                        if t.range.is_empty() {
                            continue;
                        }
                        st.format_chars(t.range.clone(), |f| {
                            let mut v = if only { Vec::new() } else { f.over.conditions.clone().unwrap_or_default() };
                            if let Some(n) = &name {
                                v.retain(|x| x != n);
                                if on {
                                    v.push(n.clone());
                                }
                            }
                            f.over.conditions = if v.is_empty() { None } else { Some(v) };
                        });
                    }
                    ok()
                })
            }
        ),
    ]
}

fn color_param(p: &Value) -> Option<[u8; 3]> {
    let a = p.get("color")?.as_array()?;
    let c = |i: usize| a.get(i).and_then(Value::as_f64).map(|v| v.clamp(0.0, 255.0) as u8);
    Some([c(0)?, c(1)?, c(2)?])
}

/// Rename (or with `None`, remove) a condition in every story's text, table cells, footnotes and
/// endnotes included, and in the paragraph and character styles. That covers the format emptied
/// text keeps for typing and a paragraph's own character overrides (left by Break Link to Style).
/// A style or a paragraph's own overrides left without conditions keep their empty list, which
/// overrides the conditions of the style they are based on or follow. Text whose last condition is
/// removed drops its override, unless its styles would then give it one ([`inherits_condition`]):
/// it keeps the empty list too. A list that was empty already stays, on text too.
fn rename_everywhere(d: &mut Document, from: &str, to: Option<&str>) {
    let fix = |conditions: &mut Option<Vec<String>>| {
        if let Some(v) = conditions {
            match to {
                Some(t) => v.iter_mut().filter(|x| *x == from).for_each(|x| *x = t.to_string()),
                None => v.retain(|x| x != from),
            }
        }
    };
    let has = |c: &Option<Vec<String>>| c.as_ref().is_some_and(|v| v.iter().any(|x| x == from));
    let holds = |st: &Story| st.formats().any(|f| has(&f.over.conditions)) || st.paras.iter().any(|p| has(&p.chars.conditions));
    let styles = Arc::clone(&d.styles);
    let fix_run = |f: &mut CharFormat, para: Option<&ParaFormat>| {
        if has(&f.over.conditions) {
            fix(&mut f.over.conditions);
            if f.over.conditions.as_ref().is_some_and(Vec::is_empty) && !para.is_some_and(|p| inherits_condition(&styles, p, &f.style, from)) {
                f.over.conditions = None;
            }
        }
    };
    for st in d.stories.values_mut() {
        let mut any = false;
        st.for_each_text(&mut |t| any = any || holds(t));
        if any {
            super::style::refs::change_texts(Arc::make_mut(st), &holds, &mut |t| {
                if t.text.is_empty() {
                    // Emptied text keeps zero-length runs with the format typing takes; formatting a range skips them.
                    for run in &mut t.chars {
                        fix_run(&mut run.format, t.paras.first());
                    }
                } else {
                    // Paragraph by paragraph, returns included: each has its own styles to inherit from.
                    let paras: Vec<_> = t
                        .para_ranges()
                        .into_iter()
                        .zip(&t.paras)
                        .map(|(r, p)| (r.start..r.end.saturating_add(1).min(t.text.len()), p.clone()))
                        .collect();
                    t.format_pieces(&paras, |f, p| fix_run(f, Some(p)));
                    let last = t.paras.last().cloned();
                    t.format_end_mark(|f| fix_run(f, last.as_ref()));
                }
                // A paragraph's own overrides keep an emptied list: it hides its style's conditions.
                for p in &mut t.paras {
                    fix(&mut p.chars.conditions);
                }
                t.rev = t.rev.wrapping_add(1);
            });
        }
    }
    let styles = d.styles_mut();
    styles.paragraph.iter_mut().for_each(|s| fix(&mut s.chars.conditions));
    styles.character.iter_mut().for_each(|s| fix(&mut s.chars.conditions));
}

/// Whether text in paragraph `para` and character style `style`, with no condition override of its
/// own, takes a condition other than `except` from its styles: from the character style, or else from
/// the paragraph (its style or own overrides) or one of its drop cap, nested, line or GREP styles,
/// wherever in the paragraph that applies.
pub(super) fn inherits_condition(styles: &Styles, para: &ParaFormat, style: &str, except: &str) -> bool {
    let other = |v: &[String]| v.iter().any(|x| x != except);
    if let Some(own) = styles.char_style_attrs(style).conditions {
        return other(&own);
    }
    let (props, base) = styles.resolve_para(para);
    other(&base.conditions)
        || props
            .nested_styles
            .iter()
            .map(|n| &n.style)
            .chain(props.nested_line_styles.iter().map(|n| &n.style))
            .chain(props.grep_styles.iter().map(|g| &g.style))
            .chain([&props.drop_cap_style])
            .any(|s| styles.char_style_attrs(s).conditions.is_some_and(|v| other(&v)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use designcraft_doc::{Footnote, Story, StoryId};
    use serde_json::json;

    use crate::Session;

    /// Condition `Draft` (with `Other` beside it) on the text of a footnote, an endnote and a
    /// footnote in a table cell, and in a paragraph and a character style.
    fn draft_everywhere() -> (Session, StoryId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Body text."})).unwrap();
        let sid = StoryId(frame["story"].as_u64().unwrap());
        for name in ["Draft", "Other"] {
            s.execute("condition.new", &json!({"name": name})).unwrap();
        }
        s.execute("style.paragraph.create", &json!({"name": "P", "chars": {"conditions": ["Draft", "Other"]}})).unwrap();
        s.execute("style.character.create", &json!({"name": "C", "chars": {"conditions": ["Draft"]}})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 4, "focus": 4})).unwrap();
        s.execute("footnote.insert", &json!({"text": "Footnote."})).unwrap();
        assert!(s.doc().unwrap().selection.text.unwrap().cell.is_some_and(|c| c.footnote_id().is_some()), "the caret is in the footnote");
        s.execute("text.move", &json!({"dir": "storyStart", "extend": true})).unwrap();
        s.execute("condition.apply", &json!({"name": "Draft"})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("endnote.insert", &json!({"text": "Endnote."})).unwrap();
        let len = s.doc().unwrap().doc.story(sid).unwrap().len();
        s.execute("text.select", &json!({"story": sid.0, "anchor": len, "focus": len})).unwrap();
        s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
        s.edit(|d, _| {
            let st = d.story_mut(sid).unwrap();
            let draft = |t: &mut Story| t.format_chars(0..t.len(), |f| f.over.conditions = Some(vec!["Draft".into()]));
            draft(&mut Arc::make_mut(&mut st.endnotes[0]).text);
            let cell = &mut Arc::make_mut(st.tables.values_mut().next().unwrap()).cells[0].text;
            let mut note = Story::new(cell.id);
            note.insert(0, "Cell note.");
            draft(&mut note);
            cell.notes.push(Arc::new(Footnote { id: 1, text: note }));
            Ok(())
        })
        .unwrap();
        (s, sid)
    }

    /// The conditions on the footnote, endnote and cell footnote text, then those of styles P and C.
    fn tags(s: &Session, sid: StoryId) -> Vec<Option<Vec<String>>> {
        let d = &s.doc().unwrap().doc;
        let st = d.story(sid).unwrap();
        let cell = &st.tables.values().next().unwrap().cells[0].text;
        let mut out: Vec<_> =
            [&st.notes[0].text, &st.endnotes[0].text, &cell.notes[0].text].map(|t| t.char_format_at(0).over.conditions.clone()).into();
        out.push(d.styles.paragraph.iter().find(|p| p.name == "P").unwrap().chars.conditions.clone());
        out.push(d.styles.character.iter().find(|c| c.name == "C").unwrap().chars.conditions.clone());
        out
    }

    fn names(v: &[&str]) -> Option<Vec<String>> {
        Some(v.iter().map(|n| n.to_string()).collect())
    }

    #[test]
    fn renaming_a_condition_reaches_notes_cells_and_styles_and_undoes() {
        let (mut s, sid) = draft_everywhere();
        let before = tags(&s, sid);
        assert_eq!(before, [names(&["Draft"]), names(&["Draft"]), names(&["Draft"]), names(&["Draft", "Other"]), names(&["Draft"])]);
        s.execute("condition.options", &json!({"name": "Draft", "to": "Review"})).unwrap();
        let after = tags(&s, sid);
        assert_eq!(after, [names(&["Review"]), names(&["Review"]), names(&["Review"]), names(&["Review", "Other"]), names(&["Review"])]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(tags(&s, sid), before, "undo brings the old name back everywhere");
    }

    #[test]
    fn deleting_a_condition_removes_it_from_notes_cells_and_styles() {
        let (mut s, sid) = draft_everywhere();
        s.execute("condition.delete", &json!({"name": "Draft"})).unwrap();
        // A new condition that takes the old name must not pick up the text or the styles.
        s.execute("condition.new", &json!({"name": "Draft"})).unwrap();
        assert_eq!(tags(&s, sid), [None, None, None, names(&["Other"]), names(&[])]);
    }

    /// A style's empty list means "no conditions" and hides those of the style it is based on:
    /// renaming or deleting a condition leaves it, and a style whose last condition is deleted
    /// does not fall back to its base's.
    #[test]
    fn a_style_without_conditions_does_not_take_its_bases_after_a_rename_or_delete() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        for name in ["Draft", "Other"] {
            s.execute("condition.new", &json!({"name": name})).unwrap();
        }
        s.execute("style.character.create", &json!({"name": "Base", "chars": {"conditions": ["Other"]}})).unwrap();
        s.execute("style.character.create", &json!({"name": "Clear", "basedOn": "Base", "chars": {"conditions": []}})).unwrap();
        s.execute("style.character.create", &json!({"name": "Last", "basedOn": "Base", "chars": {"conditions": ["Review"]}})).unwrap();
        let own = |s: &Session, n: &str| s.doc().unwrap().doc.styles.character.iter().find(|c| c.name == n).unwrap().chars.conditions.clone();
        assert_eq!(own(&s, "Clear"), names(&[]));
        s.execute("condition.options", &json!({"name": "Draft", "to": "Review"})).unwrap();
        assert_eq!(own(&s, "Clear"), names(&[]), "after a rename");
        s.execute("condition.delete", &json!({"name": "Review"})).unwrap();
        assert_eq!((own(&s, "Clear"), own(&s, "Last")), (names(&[]), names(&[])), "after a delete");
        assert_eq!(own(&s, "Base"), names(&["Other"]));
    }

    #[test]
    fn a_rename_or_delete_keeps_the_empty_list_of_other_text_in_the_same_note() {
        let (mut s, sid) = draft_everywhere();
        s.edit(|d, _| {
            let note = &mut Arc::make_mut(&mut d.story_mut(sid).unwrap().notes[0]).text;
            note.format_chars(0..1, |f| f.over.conditions = Some(vec![]));
            Ok(())
        })
        .unwrap();
        let first = |s: &Session| s.doc().unwrap().doc.story(sid).unwrap().notes[0].text.char_format_at(0).over.conditions.clone();
        s.execute("condition.options", &json!({"name": "Draft", "to": "Review"})).unwrap();
        assert_eq!(first(&s), names(&[]), "after a rename");
        s.execute("condition.delete", &json!({"name": "Review"})).unwrap();
        assert_eq!(first(&s), names(&[]), "after a delete");
    }

    /// A paragraph whose link to a style with conditions was broken keeps them as its own
    /// overrides: a rename or delete reaches them, and an emptied list stays `Some([])`.
    #[test]
    fn a_rename_or_delete_reaches_the_overrides_of_an_unlinked_paragraph() {
        let (mut s, sid) = draft_everywhere();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 1, "focus": 1})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "P"})).unwrap();
        s.execute("style.breakLink", &json!({"kind": "paragraph"})).unwrap();
        let own = |s: &Session| s.doc().unwrap().doc.story(sid).unwrap().paras[0].chars.conditions.clone();
        assert_eq!(own(&s), names(&["Draft", "Other"]), "the paragraph owns the conditions");
        s.execute("condition.options", &json!({"name": "Draft", "to": "Review"})).unwrap();
        assert_eq!(own(&s), names(&["Review", "Other"]), "after a rename");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(own(&s), names(&["Draft", "Other"]), "undo");
        s.execute("condition.delete", &json!({"name": "Draft"})).unwrap();
        s.execute("condition.new", &json!({"name": "Draft"})).unwrap();
        assert_eq!(own(&s), names(&["Other"]), "after a delete");
        s.execute("condition.delete", &json!({"name": "Other"})).unwrap();
        assert_eq!(own(&s), names(&[]), "an emptied list stays");
    }

    #[test]
    fn a_rename_or_delete_reaches_the_format_typing_takes_in_emptied_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Body"})).unwrap();
        let sid = StoryId(frame["story"].as_u64().unwrap());
        s.execute("condition.new", &json!({"name": "Draft"})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 4})).unwrap();
        s.execute("condition.apply", &json!({"name": "Draft"})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.story(sid).unwrap().text.is_empty());
        s.execute("condition.options", &json!({"name": "Draft", "to": "Review"})).unwrap();
        s.execute("text.insert", &json!({"text": "x"})).unwrap();
        let typed = |s: &Session| s.doc().unwrap().doc.story(sid).unwrap().char_format_at(0).over.conditions.clone();
        assert_eq!(typed(&s), names(&["Review"]), "typing takes the new name");
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 1})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        s.execute("condition.delete", &json!({"name": "Review"})).unwrap();
        s.execute("text.insert", &json!({"text": "y"})).unwrap();
        assert_eq!(typed(&s), None, "typing takes no condition after a delete");
    }

    #[test]
    fn deleting_a_runs_last_condition_does_not_give_it_its_styles_conditions() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "One\nTwo\nSix"})).unwrap();
        let sid = StoryId(frame["story"].as_u64().unwrap());
        s.execute("condition.new", &json!({"name": "Draft"})).unwrap();
        s.execute("condition.new", &json!({"name": "Other", "visible": false})).unwrap();
        s.execute("style.character.create", &json!({"name": "C", "chars": {"conditions": ["Other"]}})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "P", "chars": {"conditions": ["Other"]}})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "G", "para": {"grepStyles": [{"style": "C", "pattern": "i"}]}})).unwrap();
        for (at, command, style) in [(0, "style.character.apply", "C"), (4, "style.paragraph.apply", "P"), (8, "style.paragraph.apply", "G")] {
            s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at + 3})).unwrap();
            s.execute(command, &json!({"name": style})).unwrap();
            s.execute("condition.apply", &json!({"name": "Draft"})).unwrap();
        }
        s.execute("condition.delete", &json!({"name": "Draft"})).unwrap();
        let st = s.doc().unwrap().doc.story(sid).unwrap();
        assert_eq!([1, 5, 9].map(|at| st.char_format_at(at).over.conditions.clone()), [names(&[]), names(&[]), names(&[])]);
    }

    #[test]
    fn a_rename_or_delete_reaches_the_conditions_chosen_at_the_caret() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Body"})).unwrap();
        let sid = StoryId(frame["story"].as_u64().unwrap());
        for name in ["Draft", "Other"] {
            s.execute("condition.new", &json!({"name": name})).unwrap();
        }
        s.execute("style.character.create", &json!({"name": "C", "chars": {"conditions": ["Other"]}})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 4})).unwrap();
        s.execute("condition.apply", &json!({"name": "Other"})).unwrap();
        let choose = |s: &mut Session, name: &str| {
            let end = s.doc().unwrap().doc.story(sid).unwrap().len();
            s.execute("text.select", &json!({"story": sid.0, "anchor": end, "focus": end})).unwrap();
            s.execute("type.char", &json!({"conditions": [name]})).unwrap();
        };
        let type_one = |s: &mut Session| {
            s.execute("text.insert", &json!({"text": "x"})).unwrap();
            let st = s.doc().unwrap().doc.story(sid).unwrap();
            st.char_format_at(st.len()).over.conditions.clone()
        };
        choose(&mut s, "Draft");
        s.execute("condition.options", &json!({"name": "Draft", "to": "Review"})).unwrap();
        assert_eq!(type_one(&mut s), names(&["Review"]), "typing takes the new name");
        choose(&mut s, "Review");
        s.execute("condition.delete", &json!({"name": "Review"})).unwrap();
        assert_eq!(type_one(&mut s), None, "not the deleted name, nor the text's before the caret");
        s.execute("condition.new", &json!({"name": "Draft"})).unwrap();
        choose(&mut s, "Draft");
        s.execute("style.character.apply", &json!({"name": "C"})).unwrap();
        s.execute("condition.delete", &json!({"name": "Draft"})).unwrap();
        assert_eq!(type_one(&mut s), names(&[]), "the chosen style's condition stays off");
    }

    #[test]
    fn a_rename_reaches_every_empty_run_of_emptied_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": ""})).unwrap();
        let sid = StoryId(frame["story"].as_u64().unwrap());
        s.execute("condition.new", &json!({"name": "Draft"})).unwrap();
        s.edit(|d, _| {
            let st = d.story_mut(sid).unwrap();
            st.chars[0].format.over.conditions = Some(vec!["Draft".into()]);
            st.chars.push(st.chars[0].clone());
            Ok(())
        })
        .unwrap();
        s.execute("condition.options", &json!({"name": "Draft", "to": "Review"})).unwrap();
        let runs = &s.doc().unwrap().doc.story(sid).unwrap().chars;
        assert!(runs.iter().all(|r| r.format.over.conditions == names(&["Review"])), "{runs:?}");
    }

    #[test]
    fn renaming_a_condition_to_a_name_in_use_changes_nothing() {
        let (mut s, sid) = draft_everywhere();
        let before = tags(&s, sid);
        assert!(s.execute("condition.options", &json!({"name": "Draft", "to": "Other"})).is_err());
        assert_eq!(tags(&s, sid), before);
        assert!(s.doc().unwrap().doc.conditions.iter().any(|c| c.name == "Draft"));
    }

    #[test]
    fn hidden_condition_removes_text_from_the_layout() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Price: $10 / €9"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("condition.new", &json!({"name": "EU"})).unwrap();
        let eu = "Price: $10 / ".len();
        s.execute("text.select", &json!({"story": r["story"], "anchor": eu, "focus": "Price: $10 / €9".len()})).unwrap();
        s.execute("condition.apply", &json!({"name": "EU"})).unwrap();
        let end_x = |s: &Session| s.cache.get(&s.doc().unwrap().doc, sid, None).frames[0].lines[0].end_x;
        let shown = end_x(&s);
        s.execute("condition.options", &json!({"name": "EU", "visible": false})).unwrap();
        let hidden = end_x(&s);
        assert!(hidden < shown - 5.0, "{shown} → {hidden}");
        // Every byte still has a glyph (caret positions survive).
        let cs = s.cache.get(&s.doc().unwrap().doc, sid, None);
        assert!(cs.frames[0].lines[0].glyphs.iter().any(|g| g.byte >= eu && !g.visible));
        let html = s.execute("file.exportHtml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
        assert!(html.contains("$10") && !html.contains("€9"), "hidden text isn't exported");
        let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&s.doc().unwrap().doc)).unwrap();
        assert_eq!(back.conditions, s.doc().unwrap().doc.conditions, "IDML Condition");
        let bs = back.stories.values().find(|st| st.text.contains("€9")).unwrap();
        assert!(bs.chars.iter().any(|r| r.format.over.conditions.as_deref() == Some(&["EU".to_string()][..])), "AppliedConditions");
        s.execute("condition.options", &json!({"name": "EU", "to": "Europe"})).unwrap();
        let runs = &s.doc().unwrap().doc.stories[&sid].chars;
        assert!(runs.iter().any(|r| r.format.over.conditions.as_deref() == Some(&["Europe".to_string()][..])));
        s.execute("condition.delete", &json!({"name": "Europe"})).unwrap();
        assert!((end_x(&s) - shown).abs() < 0.01, "text shows again");
        assert!(s.doc().unwrap().doc.stories[&sid].chars.iter().all(|r| r.format.over.conditions.is_none()));
    }
}
