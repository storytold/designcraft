//! Copying styles of every kind: `style.duplicate` (a style or a group) and `style.copyToGroup`.
//!
//! A copy is a new style with no link to its original: the same definition and based-on, no
//! shortcut (a chord belongs to one style), the original's Export Tagging, rule stand-ins and stand-in mark. Based-on and next
//! style references between styles copied together point at the copies. Every name is checked
//! before anything changes, so one bad name refuses the whole call.

use std::collections::{HashMap, HashSet};

use designcraft_doc::{Document, MAX_GROUP_DEPTH, StyleKind, Styles, check_group_path, group_of, leaf_of, path_under};

use super::groups::{depth, group_list_param, in_group, join};
use super::kinds::{group_path_param, kind_param, names_param};
use super::{Result, Session, Value, bad, json, str_param};

/// Copies worked out before anything changes.
#[derive(Default)]
struct Copies {
    /// `(original, copy)`, in the order the copies are made.
    styles: Vec<(String, String)>,
    /// `(group, copy)` of each copied group.
    groups: Vec<(String, String)>,
    /// Group paths to store, so a copied group exists even with no style in it.
    store: Vec<String>,
    /// Each copy goes right after its original (Duplicate), not at the end of the list.
    after_original: bool,
}

impl Copies {
    fn is_empty(&self) -> bool {
        self.styles.is_empty() && self.store.is_empty()
    }

    fn apply(&self, cmd: &str, d: &mut Document, kind: StyleKind) -> Result<()> {
        let st = d.styles_mut();
        let tag = |n: &str| format!("{}:{n}", kind.tag_prefix());
        for (from, to) in &self.styles {
            copy_style(st, kind, from, to, self.after_original);
            if let Some(t) = st.export_tags.get(&tag(from)).cloned() {
                st.export_tags.insert(tag(to), t);
            }
            if kind == StyleKind::Paragraph
                && let Some(names) = st.rule_names.get(from).cloned()
            {
                st.rule_names.insert(to.clone(), names);
            }
            if kind == StyleKind::Character && st.stand_ins.contains(from) {
                st.stand_ins.insert(to.clone());
            }
        }
        let map: HashMap<&str, &str> = self.styles.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        retarget(st, kind, &map);
        for g in &self.store {
            st.groups.add(kind, g);
        }
        // A copy named after another style's missing base would close a based-on loop.
        let chain = chain_of(st, kind);
        for (_, to) in &self.styles {
            crate::cmd::table::check_no_loop(cmd, to, &chain)?;
        }
        Ok(())
    }

    fn map(pairs: &[(String, String)]) -> serde_json::Map<String, Value> {
        pairs.iter().map(|(a, b)| (a.clone(), json!(b))).collect()
    }
}

/// Copy style `from` of `kind` as `to`, with no shortcut: right after `from` (`after`) or at the
/// end of the list.
fn copy_style(st: &mut Styles, kind: StyleKind, from: &str, to: &str, after: bool) {
    macro_rules! copy_in {
        ($list:expr $(, |$c:ident| $clear:expr)?) => {{
            let list = &mut $list;
            if let Some(i) = list.iter().position(|x| x.name == from) {
                let mut copy = list[i].clone();
                copy.name = to.to_string();
                $(let $c = &mut copy; $clear;)?
                list.insert(if after { i + 1 } else { list.len() }, copy);
            }
        }};
    }
    match kind {
        StyleKind::Paragraph => copy_in!(st.paragraph, |c| c.shortcut.clear()),
        StyleKind::Character => copy_in!(st.character, |c| c.shortcut.clear()),
        StyleKind::Object => copy_in!(st.object),
        StyleKind::Cell => copy_in!(st.cell, |c| c.shortcut.clear()),
        StyleKind::Table => copy_in!(st.table, |c| c.shortcut.clear()),
    }
}

/// The copies' based-on and next style references to an original copied with them point at its
/// copy (`map`: original → copy).
fn retarget(st: &mut Styles, kind: StyleKind, map: &HashMap<&str, &str>) {
    let copies: HashSet<&str> = map.values().copied().collect();
    let fix = |r: &mut Option<String>| {
        if let Some(to) = r.as_deref().and_then(|n| map.get(n)) {
            *r = Some(to.to_string());
        }
    };
    macro_rules! copies_in {
        ($list:expr) => {
            $list.iter_mut().filter(|x| copies.contains(x.name.as_str()))
        };
    }
    match kind {
        StyleKind::Paragraph => {
            for x in copies_in!(st.paragraph) {
                fix(&mut x.based_on);
                fix(&mut x.next_style);
            }
        }
        StyleKind::Character => copies_in!(st.character).for_each(|x| fix(&mut x.based_on)),
        StyleKind::Object => copies_in!(st.object).for_each(|x| fix(&mut x.based_on)),
        StyleKind::Cell => copies_in!(st.cell).for_each(|x| fix(&mut x.based_on)),
        StyleKind::Table => copies_in!(st.table).for_each(|x| fix(&mut x.based_on)),
    }
}

/// `(name, based on)` of each of the kind's styles.
pub(super) fn chain_of(st: &Styles, kind: StyleKind) -> Vec<(String, Option<String>)> {
    macro_rules! pairs {
        ($list:expr) => {
            $list.iter().map(|x| (x.name.clone(), x.based_on.clone())).collect()
        };
    }
    match kind {
        StyleKind::Paragraph => pairs!(st.paragraph),
        StyleKind::Character => pairs!(st.character),
        StyleKind::Object => pairs!(st.object),
        StyleKind::Cell => pairs!(st.cell),
        StyleKind::Table => pairs!(st.table),
    }
}

/// Whether a copy of `name` drops its brackets: built-ins, and every bracketed name of a kind
/// whose new styles can't take one (custom object styles may).
fn bracketed(kind: StyleKind, name: &str) -> bool {
    kind.is_builtin(name) || (kind != StyleKind::Object && name.starts_with('['))
}

/// The name a copy of `name` keeps: its leaf, a built-in's without brackets.
fn copy_leaf(kind: StyleKind, name: &str) -> &str {
    if bracketed(kind, name) { name.trim_matches(['[', ']']) } else { leaf_of(name) }
}

/// Refuse copying style `name`: missing, or the kind's "no style" ([No Paragraph Style], [None]).
/// Cell style [None] is copied: its copy is an ordinary style.
fn check_copyable(cmd: &str, st: &Styles, kind: StyleKind, name: &str) -> Result<()> {
    if !st.has(kind, name) {
        return Err(bad(cmd, format!("no {} style `{name}`", kind.label())));
    }
    if name == kind.plain() && matches!(kind, StyleKind::Paragraph | StyleKind::Character | StyleKind::Object) {
        return Err(bad(cmd, format!("`{name}` can't be duplicated")));
    }
    Ok(())
}

/// Add to `copies` the copy of style `name` that Duplicate makes: "{leaf} copy" in the same group,
/// or `to` (a group in it is created when missing), unique among `taken`. `paths`: the kind's
/// groups.
fn plan_duplicate(
    cmd: &str,
    st: &Styles,
    kind: StyleKind,
    (name, to): (&str, Option<&str>),
    paths: &HashSet<String>,
    copies: &mut Copies,
    taken: &mut HashSet<String>,
) -> Result<()> {
    check_copyable(cmd, st, kind, name)?;
    let wanted = match to {
        Some(t) => {
            if bracketed(kind, t) || bracketed(kind, leaf_of(t)) {
                return Err(bad(cmd, "can't copy to a built-in name"));
            }
            if leaf_of(t).is_empty() {
                return Err(bad(cmd, format!("`{t}` has no name outside its group")));
            }
            let g = group_of(t);
            if !g.is_empty() {
                check_group_path(g).map_err(|reason| bad(cmd, format!("`{g}` is not a group name: {reason}")))?;
            }
            t.to_string()
        }
        None if bracketed(kind, name) => format!("{} copy", copy_leaf(kind, name)),
        None => join(group_of(name), &format!("{} copy", leaf_of(name))),
    };
    let copy = Styles::unique_name(|n| taken.contains(n), &wanted);
    taken.insert(copy.clone());
    let g = group_of(&copy);
    if !g.is_empty() && check_group_path(g).is_ok() && !paths.contains(g) && !copies.store.iter().any(|q| q == g) {
        copies.store.push(g.to_string());
    }
    copies.styles.push((name.to_string(), copy));
    copies.after_original = true;
    Ok(())
}

/// Duplicate styles `names` (each with its `to`) as one undo step → `{original: copy}`.
fn duplicate_styles(s: &mut Session, cmd: &str, kind: StyleKind, names: &[(String, Option<String>)]) -> Result<Vec<(String, String)>> {
    let st = &s.doc()?.doc.styles;
    let paths: HashSet<String> = st.groups_of(kind).into_iter().collect();
    let mut taken: HashSet<String> = st.names(kind).into_iter().map(str::to_string).collect();
    let mut copies = Copies::default();
    let mut seen = HashSet::new();
    for (name, to) in names.iter().filter(|(n, _)| seen.insert(n.as_str())) {
        plan_duplicate(cmd, st, kind, (name.as_str(), to.as_deref()), &paths, &mut copies, &mut taken)?;
    }
    commit(s, cmd, kind, &copies)?;
    Ok(copies.styles)
}

/// Add to `copies` a copy of group `group` at path `to`: every style in it and its subgroups
/// (unique among `taken`), and every stored group under it.
fn copy_group(cmd: &str, st: &Styles, kind: StyleKind, group: &str, to: &str, copies: &mut Copies, taken: &mut HashSet<String>) -> Result<()> {
    check_group_path(to).map_err(|reason| bad(cmd, format!("`{to}` is not a group name: {reason}")))?;
    let stored = st.groups.of(kind);
    let names: Vec<&str> =
        st.names(kind).into_iter().filter(|n| !kind.is_builtin(n) && check_group_path(group_of(n)).is_ok() && in_group(n, group).is_some()).collect();
    let deepest = stored
        .iter()
        .map(String::as_str)
        .filter(|q| path_under(q, group).is_some())
        .chain(names.iter().map(|n| group_of(n)))
        .map(depth)
        .max()
        .unwrap_or(depth(group));
    if depth(to) + deepest.saturating_sub(depth(group)) > MAX_GROUP_DEPTH {
        return Err(bad(cmd, format!("a copy of group `{group}` would nest more than {MAX_GROUP_DEPTH} levels deep")));
    }
    for n in names {
        if let Some(rest) = in_group(n, group) {
            let new = Styles::unique_name(|x| taken.contains(x), &format!("{to}{rest}"));
            taken.insert(new.clone());
            copies.styles.push((n.to_string(), new));
        }
    }
    copies.store.push(to.to_string());
    copies.store.extend(stored.iter().filter_map(|q| path_under(q, group).filter(|rest| !rest.is_empty()).map(|rest| format!("{to}{rest}"))));
    copies.groups.push((group.to_string(), to.to_string()));
    Ok(())
}

/// `to`: the copy's name; blank or absent is the default.
fn to_param(p: &Value) -> Option<String> {
    str_param(p, "to").map(str::trim).filter(|n| !n.is_empty()).map(str::to_string)
}

/// Make the copies as one undo step.
fn commit(s: &mut Session, cmd: &str, kind: StyleKind, copies: &Copies) -> Result<()> {
    if copies.is_empty() {
        return Ok(());
    }
    s.edit(|d, _| copies.apply(cmd, d, kind))
}

/// A per-kind duplicate command (`style.object.duplicate` …): `{name, to?}` for one style of
/// `kind` → `{name}`.
pub(crate) fn duplicate_as(s: &mut Session, p: &Value, kind: StyleKind, cmd: &str) -> Result<Value> {
    let name = str_param(p, "name").filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "missing name"))?.to_string();
    let made = duplicate_styles(s, cmd, kind, &[(name, to_param(p))])?;
    Ok(json!({"name": made.first().map(|(_, copy)| copy)}))
}

/// `style.duplicate {kind, name? | names? | group?, to?}` → `{name}` | `{names}` | `{group, names}`.
/// Several `names` are copied in one undo step, all or nothing. A group's copy is "{name} copy"
/// among its siblings (or `to`, a group path), made unique, with everything inside copied as Copy
/// To Group copies it.
pub(super) fn duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.duplicate";
    let kind = kind_param(ID, p)?;
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    match (given("name"), given("names"), given("group")) {
        (Some(_), None, None) => duplicate_as(s, p, kind, ID),
        (None, Some(_), None) => {
            if given("to").is_some() {
                return Err(bad(ID, "`to` names one copy; give it with `name`"));
            }
            let names = names_param(ID, p, "names")?;
            if names.is_empty() {
                return Err(bad(ID, "`names` is empty"));
            }
            let names: Vec<(String, Option<String>)> = names.into_iter().map(|n| (n, None)).collect();
            let made = duplicate_styles(s, ID, kind, &names)?;
            Ok(json!({"names": Copies::map(&made)}))
        }
        (None, None, Some(_)) => {
            let group = group_path_param(ID, p, "group")?;
            if group.is_empty() {
                return Err(bad(ID, "missing group"));
            }
            let st = &s.doc()?.doc.styles;
            let existing: HashSet<String> = st.groups_of(kind).into_iter().collect();
            if !existing.contains(&group) {
                return Err(bad(ID, format!("no group `{group}`")));
            }
            let wanted = match to_param(p) {
                Some(t) => t,
                None => join(group_of(&group), &format!("{} copy", leaf_of(&group))),
            };
            let to = Styles::unique_name(|g| existing.contains(g), &wanted);
            let mut taken: HashSet<String> = st.names(kind).into_iter().map(str::to_string).collect();
            let mut copies = Copies::default();
            copy_group(ID, st, kind, &group, &to, &mut copies, &mut taken)?;
            commit(s, ID, kind, &copies)?;
            Ok(json!({"group": to, "names": Copies::map(&copies.styles)}))
        }
        _ => Err(bad(ID, "give one of `name`, `names` or `group`")),
    }
}

/// `style.copyToGroup {kind, names?, groups?, group}` → `{copied: {old: new}, groups: {old: new}}`.
/// A copied style keeps its leaf name in `group` ("" the root); a copied group arrives as a
/// subgroup keeping its name. Names already taken get " 2".
pub(super) fn copy_to_group(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.copyToGroup";
    let kind = kind_param(ID, p)?;
    let names = names_param(ID, p, "names")?;
    let groups = group_list_param(ID, p, "groups")?;
    let target = group_path_param(ID, p, "group")?;
    let st = &s.doc()?.doc.styles;
    let mut paths: HashSet<String> = st.groups_of(kind).into_iter().collect();
    if !target.is_empty() && !paths.contains(&target) {
        return Err(bad(ID, format!("no group `{target}`")));
    }
    for n in &names {
        check_copyable(ID, st, kind, n)?;
    }
    if let Some(g) = groups.iter().find(|g| !paths.contains(*g)) {
        return Err(bad(ID, format!("no group `{g}`")));
    }
    // A group or style inside another group being copied goes along with it; a name given twice
    // is copied once.
    let mut seen = HashSet::new();
    let groups: Vec<&String> =
        groups.iter().filter(|g| seen.insert(g.as_str())).filter(|g| !groups.iter().any(|o| in_group(g, o).is_some())).collect();
    let mut seen = HashSet::new();
    let names: Vec<&String> = names.iter().filter(|n| seen.insert(n.as_str())).filter(|n| !groups.iter().any(|g| in_group(n, g).is_some())).collect();

    let mut taken: HashSet<String> = st.names(kind).into_iter().map(str::to_string).collect();
    let mut copies = Copies::default();
    for g in groups {
        let to = Styles::unique_name(|x| paths.contains(x), &join(&target, leaf_of(g)));
        copy_group(ID, st, kind, g, &to, &mut copies, &mut taken)?;
        paths.insert(to);
    }
    for n in names {
        let leaf = copy_leaf(kind, n);
        // At the root a bracketed leaf would read as a built-in name, so the copy drops the brackets.
        let leaf = if target.is_empty() && bracketed(kind, leaf) { leaf.trim_matches(['[', ']']) } else { leaf };
        if leaf.is_empty() {
            return Err(bad(ID, format!("`{n}` has no name outside its group")));
        }
        let to = Styles::unique_name(|x| taken.contains(x), &join(&target, leaf));
        taken.insert(to.clone());
        copies.styles.push((n.clone(), to));
    }
    commit(s, ID, kind, &copies)?;
    Ok(json!({"copied": Copies::map(&copies.styles), "groups": Copies::map(&copies.groups)}))
}
