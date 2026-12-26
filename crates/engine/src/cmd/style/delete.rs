//! Deleting styles of every kind: `style.delete` (one style or several) and `style.group.delete`
//! (a group with every style and group in it), each one undo step.
//!
//! Each style goes through its kind's delete ([`super::paragraph::delete_text_style`],
//! [`super::object::delete_object_style`], the table delete helpers), which the per-kind delete
//! commands share through [`delete_as`]. Every name and replacement is checked before anything
//! changes, so one bad name refuses the whole call.

use std::collections::{BTreeMap, HashSet};

use designcraft_doc::{Document, NO_CHAR_STYLE, StyleKind, Styles, check_group_path, group_of};

use super::groups::in_group;
use super::kinds::{group_path_param, kind_param, names_param};
use super::paragraph::LostLook;
use super::{Result, Session, Value, bad, json, str_param};

/// One style to delete, the style its uses take instead, and whether Preserve Formatting is on.
struct Doomed {
    name: String,
    repl: String,
    preserve: bool,
}

/// What each deletion did: the style, its replacement, and how many items took the replacement
/// (object styles; 0 for the other kinds).
pub(crate) type Deleted = Vec<(String, String, usize)>;

/// A deletion's result: what each deletion did, and what Preserve Formatting couldn't keep, for each style where it
/// couldn't keep everything.
pub(crate) struct Outcome {
    pub(crate) done: Deleted,
    pub(crate) lost: Vec<LostLook>,
}

/// `replaceWith`: a style name; absent or null is the kind's default replacement.
fn replace_param(cmd: &str, p: &Value, kind: StyleKind) -> Result<String> {
    match p.get("replaceWith") {
        None | Some(Value::Null) => Ok(kind.default_replacement().to_string()),
        Some(Value::String(r)) => Ok(r.clone()),
        Some(v) => Err(bad(cmd, format!("`replaceWith` must be a style name, not {v}"))),
    }
}

/// `preserveFormatting`: absent or null is on.
fn preserve_param(cmd: &str, p: &Value) -> Result<bool> {
    match p.get("preserveFormatting") {
        None | Some(Value::Null) => Ok(true),
        Some(Value::Bool(keep)) => Ok(*keep),
        Some(_) => Err(bad(cmd, "`preserveFormatting` must be true or false")),
    }
}

/// Whether style `name` of `kind` can be named (as a replacement). Documents from before
/// character style [None] was listed still have it.
fn exists(st: &Styles, kind: StyleKind, name: &str) -> bool {
    st.has(kind, name) || (kind == StyleKind::Character && name == NO_CHAR_STYLE)
}

/// Refuse the whole deletion when any style or replacement is wrong. `group`: the group being
/// deleted, for the message about a replacement inside it.
fn check(cmd: &str, st: &Styles, kind: StyleKind, doomed: &[Doomed], group: Option<&str>) -> Result<()> {
    let names: HashSet<&str> = doomed.iter().map(|x| x.name.as_str()).collect();
    for Doomed { name, repl, .. } in doomed {
        if kind.is_builtin(name) {
            return Err(bad(cmd, format!("`{name}` is built in and can't be deleted")));
        }
        if !exists(st, kind, name) {
            return Err(bad(cmd, format!("no {} style `{name}`", kind.label())));
        }
        if repl == name {
            return Err(bad(cmd, "`replaceWith` can't be the deleted style"));
        }
        if names.contains(repl.as_str()) {
            return Err(bad(
                cmd,
                match group {
                    Some(_) => format!("`{repl}` is deleted with the group"),
                    None => format!("`{repl}` is deleted too, so it can't replace another style"),
                },
            ));
        }
        if !exists(st, kind, repl) {
            return Err(bad(cmd, format!("no {} style `{repl}` to replace it with", kind.label())));
        }
    }
    Ok(())
}

/// Delete one style through its kind's delete. Preserve Formatting acts only with the kind's
/// plain replacement: text keeps its look as local overrides, cells and tables keep the deleted
/// style's settings; off, they lose them.
/// The second value is what kept no look (text and table styles with Preserve Formatting).
fn delete_one(d: &mut Document, kind: StyleKind, name: &str, repl: &str, preserve: bool) -> std::result::Result<(usize, Option<LostLook>), String> {
    let plain = repl == kind.plain();
    match kind {
        StyleKind::Paragraph => super::paragraph::delete_text_style(d, true, name, repl, preserve && plain).map(|lost| (0, lost)),
        StyleKind::Character => super::paragraph::delete_text_style(d, false, name, repl, preserve && plain).map(|lost| (0, lost)),
        StyleKind::Object => super::object::delete_object_style(d, name, repl).map(|n| (n, None)),
        StyleKind::Cell => crate::cmd::table::delete_cell_style(d, name, repl, plain && !preserve).map(|()| (0, None)),
        StyleKind::Table => {
            let lost = if plain && preserve { LostLook::of_table(d, name) } else { None };
            crate::cmd::table::delete_table_style(d, name, repl, plain && !preserve).map(|()| (0, lost))
        }
    }
}

/// The positions of `doomed`, each style before the styles it is based on: a style that keeps its text's look must
/// be resolved while its based-on chain is whole, and deleting a parent re-bases its children.
fn deepest_first(st: &Styles, kind: StyleKind, doomed: &[Doomed]) -> Vec<usize> {
    let parents: std::collections::HashMap<String, Option<String>> = super::copies::chain_of(st, kind).into_iter().collect();
    let depth = |name: &str| {
        let mut n = 0;
        let mut at = parents.get(name).cloned().flatten();
        // Bounded by the list length, so a based-on loop can't hang.
        while let Some(p) = at.filter(|_| n < parents.len()) {
            n += 1;
            at = parents.get(&p).cloned().flatten();
        }
        n
    };
    let mut order: Vec<usize> = (0..doomed.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(depth(&doomed[i].name)));
    order
}

/// Delete `doomed` in one undo step, and with `group` every stored group path under it (the group it is in stays
/// stored); without `group`, the groups the styles were in stay stored. The caret's pending character style follows
/// its replacement.
fn run(s: &mut Session, cmd: &str, kind: StyleKind, doomed: &[Doomed], group: Option<&str>) -> Result<Outcome> {
    if kind == StyleKind::Object && doomed.iter().any(|x| !x.preserve) {
        return Err(bad(cmd, "Preserve Formatting off is not available for object styles yet"));
    }
    check(cmd, &s.doc()?.doc.styles, kind, doomed, group)?;
    let order = deepest_first(&s.doc()?.doc.styles, kind, doomed);
    let done = s.edit(|d, _| {
        let mut done = vec![None; doomed.len()];
        let mut lost = vec![None; doomed.len()];
        super::refs::one_entry_each(d, kind, &doomed.iter().map(|x| (x.name.as_str(), x.repl.as_str())).collect(), true);
        for at in order {
            let Doomed { name, repl, preserve } = &doomed[at];
            let (restyled, kept_not) = delete_one(d, kind, name, repl, *preserve).map_err(|e| bad(cmd, e))?;
            // The replacement keeps its own Export Tagging.
            d.styles_mut().export_tags.remove(&format!("{}:{name}", kind.tag_prefix()));
            done[at] = Some((name.clone(), repl.clone(), restyled));
            lost[at] = kept_not;
        }
        let lost: Vec<LostLook> = lost.into_iter().flatten().collect();
        let done: Vec<_> = done.into_iter().flatten().collect();
        if let Some(g) = group {
            d.styles_mut().groups.remove_tree(kind, g);
            // The group it was in stays, as it does when the group moves out.
            let parent = group_of(g);
            if !parent.is_empty() && check_group_path(parent).is_ok() {
                d.styles_mut().groups.add(kind, parent);
            }
        } else {
            // A group stays when its last style goes, as it does when its styles move out.
            for Doomed { name, .. } in doomed {
                let left = group_of(name);
                if !left.is_empty() && check_group_path(left).is_ok() {
                    d.styles_mut().groups.add(kind, left);
                }
            }
        }
        Ok(Outcome { done, lost })
    })?;
    if kind == StyleKind::Character {
        // As every stored use does; [None] leaves the caret without one.
        for Doomed { name, repl, .. } in doomed {
            if repl == NO_CHAR_STYLE {
                crate::cmd::text::drop_typing_char_style(s, name);
            } else {
                crate::cmd::text::rename_typing_char_style(s, name, repl);
            }
        }
    }
    Ok(done)
}

/// `{deleted: [names], replacedWith: {name: replacement}, warnings?, lostLook?}`.
fn report(out: &Outcome) -> Value {
    let replaced: serde_json::Map<String, Value> = out.done.iter().map(|(n, r, _)| (n.clone(), json!(r))).collect();
    let mut r = json!({"deleted": out.done.iter().map(|(n, _, _)| n).collect::<Vec<_>>(), "replacedWith": replaced});
    add_lost(&mut r, &out.lost);
    r
}

/// A per-kind delete command's result: null, or `{warnings, lostLook}` when Preserve Formatting couldn't keep a look.
pub(crate) fn warnings_only(out: Outcome) -> Value {
    if out.lost.is_empty() {
        return Value::Null;
    }
    let mut r = json!({});
    add_lost(&mut r, &out.lost);
    r
}

/// `warnings`: one English sentence per style; `lostLook`: the same as data, `[{style, replacedWith, paragraphStyles,
/// paragraphSettings, footnoteReference, footnoteMarks, toc, endnotes, linkedFiles}]`, which the window words in its
/// own language.
fn add_lost(r: &mut Value, lost: &[LostLook]) {
    if lost.is_empty() {
        return;
    }
    let text = |l: &LostLook| {
        format!("Preserve Formatting can't keep the look `{}` gave to {}: they use `{}` instead", l.style, l.places().join(", "), l.replacement)
    };
    r["warnings"] = json!(lost.iter().map(text).collect::<Vec<_>>());
    let data = |l: &LostLook| {
        json!({
            "style": l.style,
            "replacedWith": l.replacement,
            "paragraphStyles": l.paragraph_styles,
            "paragraphSettings": l.paragraph_settings,
            "footnoteReference": l.footnote_reference,
            "footnoteMarks": l.footnote_marks,
            "toc": l.toc,
            "endnotes": l.endnotes,
            "linkedFiles": l.linked_files,
        })
    };
    r["lostLook"] = json!(lost.iter().map(data).collect::<Vec<_>>());
}

/// A per-kind delete command (`style.paragraph.delete` …): `{name, replaceWith?,
/// preserveFormatting?}` for one style of `kind`.
pub(crate) fn delete_as(s: &mut Session, p: &Value, kind: StyleKind, cmd: &str) -> Result<Outcome> {
    let name = str_param(p, "name").filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "missing name"))?.to_string();
    let repl = replace_param(cmd, p, kind)?;
    let preserve = preserve_param(cmd, p)?;
    run(s, cmd, kind, &[Doomed { name, repl, preserve }], None)
}

/// `style.delete {kind, name? | names?, replaceWith?, preserveFormatting?}` → `{deleted, replacedWith}`.
pub(super) fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.delete";
    let kind = kind_param(ID, p)?;
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let names = match (given("name"), given("names")) {
        (Some(Value::String(n)), None) if !n.is_empty() => vec![n.clone()],
        (None, Some(_)) => names_param(ID, p, "names")?,
        _ => return Err(bad(ID, "give `name` or `names`")),
    };
    if names.is_empty() {
        return Err(bad(ID, "`names` is empty"));
    }
    let repl = replace_param(ID, p, kind)?;
    let preserve = preserve_param(ID, p)?;
    let mut seen = HashSet::new();
    let doomed: Vec<Doomed> =
        names.into_iter().filter(|n| seen.insert(n.clone())).map(|name| Doomed { name, repl: repl.clone(), preserve }).collect();
    let done = run(s, ID, kind, &doomed, None)?;
    Ok(report(&done))
}

/// `style.group.delete {kind, group, replaceWith?, replace?, preserveFormatting?, preserve?}` →
/// `{deleted, replacedWith}`: every style in the group and its subgroups goes, each replaced by
/// `replace[name]`, else `replaceWith`, else the kind's default, with Preserve Formatting
/// `preserve[name]`, else `preserveFormatting`; so does every stored group under it.
pub(super) fn delete_group(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.group.delete";
    let kind = kind_param(ID, p)?;
    let group = group_path_param(ID, p, "group")?;
    if group.is_empty() {
        return Err(bad(ID, "missing group"));
    }
    let repl = replace_param(ID, p, kind)?;
    let preserve = preserve_param(ID, p)?;
    let replace: BTreeMap<String, String> = match p.get("replace") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(Value::Object(m)) => m
            .iter()
            .map(|(k, v)| {
                v.as_str().map(|r| (k.clone(), r.to_string())).ok_or_else(|| bad(ID, format!("`replace` of `{k}` must be a style name, not {v}")))
            })
            .collect::<Result<_>>()?,
        Some(v) => return Err(bad(ID, format!("`replace` must map style names to their replacements, not {v}"))),
    };
    let keep: BTreeMap<String, bool> = match p.get("preserve") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(Value::Object(m)) => m
            .iter()
            .map(|(k, v)| v.as_bool().map(|b| (k.clone(), b)).ok_or_else(|| bad(ID, format!("`preserve` of `{k}` must be true or false, not {v}"))))
            .collect::<Result<_>>()?,
        Some(v) => return Err(bad(ID, format!("`preserve` must map style names to true or false, not {v}"))),
    };
    let st = &s.doc()?.doc.styles;
    if !st.groups_of(kind).contains(&group) {
        return Err(bad(ID, format!("no group `{group}`")));
    }
    // The styles the group tree shows under the group: built-ins and styles whose group isn't a
    // group name sit at the root.
    let names: Vec<String> = st
        .names(kind)
        .into_iter()
        .filter(|n| !kind.is_builtin(n) && in_group(n, &group).is_some() && check_group_path(group_of(n)).is_ok())
        .map(str::to_string)
        .collect();
    if let Some(k) = replace.keys().chain(keep.keys()).find(|k| !names.contains(k)) {
        return Err(bad(ID, format!("`{k}` is not in group `{group}`")));
    }
    let doomed: Vec<Doomed> = names
        .into_iter()
        .map(|name| Doomed { repl: replace.get(&name).unwrap_or(&repl).clone(), preserve: keep.get(&name).copied().unwrap_or(preserve), name })
        .collect();
    let done = run(s, ID, kind, &doomed, Some(group.as_str()))?;
    Ok(report(&done))
}

/// Before text style `name` goes for the plain replacement: every paragraph (`para`) or run using
/// it, in every story (frames, table cells, footnotes, endnotes), takes the style's formatting as
/// local overrides, as Break Link to Style does, so the text looks the same.
pub(super) fn unlink_text_uses(d: &mut Document, para: bool, name: &str) {
    use crate::cmd::text::format::{unlink_para, unlink_run};
    let styles = d.styles.clone();
    let kind = if para { StyleKind::Paragraph } else { StyleKind::Character };
    for sid in super::refs::stories_using(d, kind, name) {
        let Some(story) = d.story_mut(sid) else { continue };
        let holds = |st: &designcraft_doc::Story| super::refs::text_uses(st, para, name);
        super::refs::change_texts(story, &holds, &mut |st| {
            if para {
                st.paras.iter_mut().filter(|f| f.style == name).for_each(|f| unlink_para(&styles, f));
            } else {
                let paras: Vec<_> = st.paras.iter().map(|f| styles.resolve_para(f).1).collect();
                let len = st.text.len();
                for (pi, (r, pc)) in st.para_ranges().into_iter().zip(&paras).enumerate() {
                    // A paragraph's return belongs to it.
                    st.format_para_chars(pi, r.start..(r.end + 1).min(len), |f| {
                        if f.style == name {
                            unlink_run(&styles, pc, f);
                        }
                    });
                }
                // An empty story's one run holds the format typing takes.
                if let (Some(run), Some(pc)) = (st.chars.first_mut(), paras.first())
                    && run.len == 0
                    && run.format.style == name
                {
                    unlink_run(&styles, pc, &mut run.format);
                }
            }
            st.rev = st.rev.wrapping_add(1);
        });
    }
}
