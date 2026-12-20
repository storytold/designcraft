//! Style groups for every kind: `style.group` (move styles and groups), `style.group.create`,
//! `style.group.rename`, plus `style.setDefault` and `style.list`.
//!
//! Moving a style is a rename through [`rename_style_of`], so every use follows. A group a style
//! or subgroup leaves is stored ([`designcraft_doc::StyleGroups`]), so it stays, empty. Each
//! command checks every name it is given before it changes anything, and leaves no undo step when
//! nothing would change.

use std::collections::HashSet;

use designcraft_doc::{Document, MAX_GROUP_DEPTH, NO_PARA_STYLE, StyleKind, Styles, check_group_path, group_of, leaf_of, path_under};

use super::kinds::{follow_at_caret, group_path_param, kind_param, names_param, rename_style_of};
use super::sort::reorder_kind;
use super::{Result, Session, Value, bad, json, str_param};

/// `group/leaf`, or `leaf` at the root.
pub(super) fn join(group: &str, leaf: &str) -> String {
    if group.is_empty() { leaf.to_string() } else { format!("{group}/{leaf}") }
}

pub(super) fn depth(path: &str) -> usize {
    if path.is_empty() { 0 } else { path.split('/').count() }
}

/// The rest ("/…") of style `name` when it sits in group `g` or one of its subgroups.
pub(super) fn in_group<'a>(name: &'a str, g: &str) -> Option<&'a str> {
    path_under(name, g).filter(|rest| !rest.is_empty())
}

/// `p[key]` as a list of group paths, each checked.
pub(super) fn group_list_param(cmd: &str, p: &Value, key: &str) -> Result<Vec<String>> {
    let groups = names_param(cmd, p, key)?;
    for g in &groups {
        check_group_path(g).map_err(|reason| bad(cmd, format!("`{g}` is not a group name: {reason}")))?;
    }
    Ok(groups)
}

/// What a move changes, worked out before anything changes.
#[derive(Default)]
struct Moves {
    /// Style renames, in the order they apply.
    renames: Vec<(String, String)>,
    /// Stored groups that move with a group: `(from, to)`.
    trees: Vec<(String, String)>,
    /// Groups that styles or subgroups leave; stored so they stay.
    keep: Vec<String>,
    /// The kind's new list order (indices into the list as it is), when `before` moves styles.
    order: Option<Vec<usize>>,
}

impl Moves {
    fn is_empty(&self) -> bool {
        self.renames.is_empty() && self.trees.is_empty() && self.order.is_none()
    }

    fn renamed(&self) -> serde_json::Map<String, Value> {
        self.renames.iter().map(|(from, to)| (from.clone(), json!(to))).collect()
    }

    fn apply(&self, d: &mut Document, kind: StyleKind) -> std::result::Result<(), String> {
        for (from, to) in &self.renames {
            rename_style_of(d, kind, from, to)?;
        }
        let groups = &mut d.styles_mut().groups;
        for (from, to) in &self.trees {
            groups.move_tree(kind, from, to);
        }
        for g in &self.keep {
            groups.add(kind, g);
        }
        if let Some(order) = &self.order {
            reorder_kind(d.styles_mut(), kind, order);
        }
        Ok(())
    }
}

/// The moves that put styles `names` and groups `groups` into group `target` ("" the root), the
/// moved styles just before style `before` when given. Refuses the whole move when any name is
/// wrong.
fn plan_moves(cmd: &str, st: &Styles, kind: StyleKind, names: &[String], groups: &[String], target: &str, before: Option<&str>) -> Result<Moves> {
    let list = st.names(kind);
    let existing: HashSet<String> = st.groups_of(kind).into_iter().collect();
    for n in names {
        if kind.is_builtin(n) {
            return Err(bad(cmd, format!("`{n}` is built in")));
        }
        if !list.contains(&n.as_str()) {
            return Err(bad(cmd, format!("no {} style `{n}`", kind.label())));
        }
        // An empty name means no style on a cell and [Basic Table] on a table.
        if leaf_of(n).is_empty() {
            return Err(bad(cmd, format!("`{n}` has no name outside its group")));
        }
    }
    for g in groups {
        if !existing.contains(g) {
            return Err(bad(cmd, format!("no group `{g}`")));
        }
        if path_under(target, g).is_some() {
            return Err(bad(cmd, format!("group `{g}` can't move into itself")));
        }
    }
    // A group or style inside another group being moved goes along with it; a name given twice
    // moves once.
    let mut seen = HashSet::new();
    let groups: Vec<&String> =
        groups.iter().filter(|g| seen.insert(g.as_str())).filter(|g| !groups.iter().any(|o| in_group(g, o).is_some())).collect();
    let mut seen = HashSet::new();
    let names: Vec<&String> = names.iter().filter(|n| seen.insert(n.as_str())).filter(|n| !groups.iter().any(|g| in_group(n, g).is_some())).collect();

    let mut taken: HashSet<String> = list.iter().map(|n| n.to_string()).collect();
    let mut paths = existing.clone();
    let mut moves = Moves::default();
    let mut moved: Vec<&str> = Vec::new();
    // A style whose own group isn't a valid path sits at the root of the tree, so it is in no group.
    let grouped = |n: &&str| !kind.is_builtin(n) && check_group_path(group_of(n)).is_ok();
    for g in groups {
        moved.extend(list.iter().copied().filter(grouped).filter(|n| in_group(n, g).is_some()));
        let wanted = join(target, leaf_of(g));
        if wanted == *g {
            continue;
        }
        let to = Styles::unique_name(|x| paths.contains(x), &wanted);
        check_group_path(&to).map_err(|reason| bad(cmd, format!("`{to}` is not a group name: {reason}")))?;
        let deepest = existing.iter().filter(|q| path_under(q, g).is_some()).map(|q| depth(q.as_str())).max().unwrap_or(depth(g));
        if depth(&to) + deepest - depth(g) > MAX_GROUP_DEPTH {
            return Err(bad(cmd, format!("group `{g}` would nest more than {MAX_GROUP_DEPTH} levels deep")));
        }
        for n in list.iter().filter(|n| grouped(n)) {
            if let Some(rest) = in_group(n, g) {
                let new = Styles::unique_name(|x| taken.contains(x), &format!("{to}{rest}"));
                taken.remove(*n);
                taken.insert(new.clone());
                moves.renames.push((n.to_string(), new));
            }
        }
        let moved_paths: Vec<String> = paths.iter().filter_map(|q| path_under(q, g).map(|rest| format!("{to}{rest}"))).collect();
        paths.retain(|q| path_under(q, g).is_none());
        paths.extend(moved_paths);
        moves.trees.push((g.clone(), to));
        let parent = group_of(g);
        if !parent.is_empty() {
            moves.keep.push(parent.to_string());
        }
    }
    for n in names {
        moved.push(n.as_str());
        let wanted = join(target, leaf_of(n));
        if wanted == *n {
            continue;
        }
        let to = Styles::unique_name(|x| taken.contains(x), &wanted);
        if kind != StyleKind::Object && to.starts_with('[') {
            return Err(bad(cmd, format!("`{n}` can't move to `{to}`: a name starting with `[` reads as a built-in style")));
        }
        taken.remove(n.as_str());
        taken.insert(to.clone());
        moves.renames.push((n.clone(), to));
        let left = group_of(n);
        if !left.is_empty() && check_group_path(left).is_ok() {
            moves.keep.push(left.to_string());
        }
    }
    if let Some(b) = before {
        let Some(at) = list.iter().position(|n| *n == b) else { return Err(bad(cmd, format!("no {} style `{b}`", kind.label()))) };
        let b_group = if kind.is_builtin(b) { "" } else { group_of(b) };
        if b_group != target {
            return Err(bad(cmd, format!("`{b}` is not in group `{target}`")));
        }
        if moved.contains(&b) {
            return Err(bad(cmd, format!("`{b}` is moved itself, so the styles can't go before it")));
        }
        let is_moved = |i: &usize| moved.contains(&list[*i]);
        let (mut order, rest): (Vec<usize>, Vec<usize>) = (0..list.len()).partition(|i| !is_moved(i));
        let at = order.iter().position(|&i| i == at).unwrap_or(order.len());
        order.splice(at..at, rest);
        if order.iter().enumerate().any(|(i, &j)| i != j) {
            moves.order = Some(order);
        }
    }
    Ok(moves)
}

/// Apply `moves` (and `also`, a change of its own) as one undo step, none when nothing changes;
/// the caret's character style follows a rename. Returns the renames.
fn commit(
    s: &mut Session,
    cmd: &str,
    kind: StyleKind,
    moves: &Moves,
    also: Option<&dyn Fn(&mut Document)>,
) -> Result<serde_json::Map<String, Value>> {
    if moves.is_empty() && also.is_none() {
        return Ok(serde_json::Map::new());
    }
    s.edit(|d, _| {
        if let Some(f) = also {
            f(d);
        }
        let before = based_on_catalog(d, kind);
        moves.apply(d, kind).map_err(|e| bad(cmd, e))?;
        // A rename to the name a style's missing base has would base it on itself.
        if let (Some(before), Some(after)) = (before, based_on_catalog(d, kind)) {
            crate::cmd::table::check_renames_no_loop(cmd, &moves.renames, &before, &after)?;
        }
        Ok(())
    })?;
    let renamed = moves.renamed();
    follow_at_caret(s, kind, &renamed);
    Ok(renamed)
}

/// Each cell or table style's name and base, for the loop check of a move; `None` for the other kinds.
fn based_on_catalog(d: &Document, kind: StyleKind) -> Option<Vec<(String, Option<String>)>> {
    match kind {
        StyleKind::Cell => Some(d.styles.cell.iter().map(|c| (c.name.clone(), c.based_on.clone())).collect()),
        StyleKind::Table => Some(d.styles.table.iter().map(|t| (t.name.clone(), t.based_on.clone())).collect()),
        _ => None,
    }
}

/// `style.group {kind, names?, groups?, group, before?}` → `{renamed}`.
pub(super) fn group(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.group";
    let kind = match p.get("kind") {
        None | Some(Value::Null) => StyleKind::Paragraph,
        Some(_) => kind_param(ID, p)?,
    };
    let names = names_param(ID, p, "names")?;
    let groups = group_list_param(ID, p, "groups")?;
    // The target may start and end with one "/", which is dropped.
    let target = match p.get("group") {
        Some(Value::String(g)) => {
            let g = g.strip_prefix('/').unwrap_or(g);
            group_path_param(ID, &json!({"group": g.strip_suffix('/').unwrap_or(g)}), "group")?
        }
        _ => group_path_param(ID, p, "group")?,
    };
    let before = match p.get("before") {
        None | Some(Value::Null) => None,
        Some(Value::String(b)) => Some(b.as_str()),
        Some(v) => return Err(bad(ID, format!("`before` must be a style name, not {v}"))),
    };
    let moves = plan_moves(ID, &s.doc()?.doc.styles, kind, &names, &groups, &target, before)?;
    let groups: serde_json::Map<String, Value> = moves.trees.iter().map(|(from, to)| (from.clone(), json!(to))).collect();
    let renamed = commit(s, ID, kind, &moves, None)?;
    Ok(json!({"renamed": renamed, "groups": groups}))
}

/// `style.group.create {kind, name?, parent?, names?}` → `{group, renamed}`.
pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.group.create";
    let kind = kind_param(ID, p)?;
    let parent = group_path_param(ID, p, "parent")?;
    let names = names_param(ID, p, "names")?;
    let name = match p.get("name") {
        None | Some(Value::Null) => None,
        Some(Value::String(n)) => Some(n.trim()),
        Some(v) => return Err(bad(ID, format!("`name` must be a group name, not {v}"))),
    };
    if let Some(n) = name.filter(|n| n.contains('/')) {
        return Err(bad(ID, format!("`{n}` is a group name, without `/`")));
    }
    let st = &s.doc()?.doc.styles;
    let existing: HashSet<String> = st.groups_of(kind).into_iter().collect();
    if !parent.is_empty() && !existing.contains(&parent) {
        return Err(bad(ID, format!("no group `{parent}`")));
    }
    let path = match name {
        Some(n) => join(&parent, n),
        None => (1..=usize::MAX).map(|i| join(&parent, &format!("Style Group {i}"))).find(|g| !existing.contains(g)).unwrap_or_default(),
    };
    check_group_path(&path).map_err(|reason| bad(ID, format!("`{path}` is not a group name: {reason}")))?;
    if existing.contains(&path) {
        return Err(bad(ID, format!("a group `{path}` already exists")));
    }
    let moves = plan_moves(ID, st, kind, &names, &[], &path, None)?;
    let renamed = commit(s, ID, kind, &moves, Some(&|d: &mut Document| d.styles_mut().groups.add(kind, &path)))?;
    Ok(json!({"group": path, "renamed": renamed}))
}

/// `style.group.rename {kind, group, to}` → `{group, renamed}`: `to` is the group's new last level.
pub(super) fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.group.rename";
    let kind = kind_param(ID, p)?;
    let group = group_path_param(ID, p, "group")?;
    if group.is_empty() {
        return Err(bad(ID, "missing group"));
    }
    let to = str_param(p, "to").map(str::trim).ok_or_else(|| bad(ID, "missing to"))?;
    if to.contains('/') {
        return Err(bad(ID, format!("`{to}` is a group name, without `/`")));
    }
    let st = &s.doc()?.doc.styles;
    let existing: HashSet<String> = st.groups_of(kind).into_iter().collect();
    if !existing.contains(&group) {
        return Err(bad(ID, format!("no group `{group}`")));
    }
    let new = join(group_of(&group), to);
    check_group_path(&new).map_err(|reason| bad(ID, format!("`{new}` is not a group name: {reason}")))?;
    if new == group {
        return Ok(json!({"group": group, "renamed": {}}));
    }
    if existing.contains(&new) {
        return Err(bad(ID, format!("a group `{new}` already exists")));
    }
    let mut moves = Moves::default();
    for n in st.names(kind).into_iter().filter(|n| !kind.is_builtin(n) && check_group_path(group_of(n)).is_ok()) {
        if let Some(rest) = in_group(n, &group) {
            moves.renames.push((n.to_string(), format!("{new}{rest}")));
        }
    }
    moves.trees.push((group.clone(), new.clone()));
    let renamed = commit(s, ID, kind, &moves, None)?;
    Ok(json!({"group": new, "renamed": renamed}))
}

/// `style.setDefault {kind: paragraph|character, name}` → `{name}`: the default style for new text
/// (new text doesn't take the character default yet).
pub(super) fn set_default(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.setDefault";
    let kind = kind_param(ID, p)?;
    if !matches!(kind, StyleKind::Paragraph | StyleKind::Character) {
        return Err(bad(ID, format!("{} styles have no default for new text; kind is paragraph or character", kind.label())));
    }
    let name = str_param(p, "name").ok_or_else(|| bad(ID, "missing name"))?.to_string();
    if kind == StyleKind::Paragraph && name == NO_PARA_STYLE {
        return Err(bad(ID, "new text needs a paragraph style"));
    }
    let st = &s.doc()?.doc.styles;
    if !st.has(kind, &name) {
        return Err(bad(ID, format!("no {} style `{name}`", kind.label())));
    }
    let current = if kind == StyleKind::Paragraph { &st.default_paragraph } else { &st.default_character };
    if *current == name {
        return Ok(json!({"name": name}));
    }
    s.edit(|d, _| {
        let st = d.styles_mut();
        let field = if kind == StyleKind::Paragraph { &mut st.default_paragraph } else { &mut st.default_character };
        *field = name.clone();
        Ok(json!({"name": name}))
    })
}

/// `style.list {}`: the styles of each kind, their shortcuts, groups and defaults.
pub(super) fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let st = &s.doc()?.doc.styles;
    let shortcuts = |styles: Vec<(&String, &String)>| -> serde_json::Map<String, Value> {
        styles.into_iter().filter(|(_, sc)| !sc.is_empty()).map(|(n, sc)| (n.clone(), json!(sc))).collect()
    };
    let groups: serde_json::Map<String, Value> = StyleKind::ALL.into_iter().map(|k| (k.id().to_string(), json!(st.groups_of(k)))).collect();
    Ok(json!({
        "shortcuts": {
            "paragraph": shortcuts(st.paragraph.iter().map(|p| (&p.name, &p.shortcut)).collect()),
            "character": shortcuts(st.character.iter().map(|c| (&c.name, &c.shortcut)).collect()),
            "cell": shortcuts(st.cell.iter().map(|c| (&c.name, &c.shortcut)).collect()),
            "table": shortcuts(st.table.iter().map(|t| (&t.name, &t.shortcut)).collect()),
        },
        "paragraph": st.names(StyleKind::Paragraph),
        "character": st.names(StyleKind::Character),
        "object": st.names(StyleKind::Object),
        "cell": st.names(StyleKind::Cell),
        "table": st.names(StyleKind::Table),
        // The style `table.insert` without `tableStyle` applies: [Basic Table] when the default names none.
        "defaultTable": Some(&st.default_table)
            .filter(|n| !n.is_empty() && st.table.iter().any(|t| t.name == **n))
            .map_or(designcraft_doc::BASIC_TABLE, |n| n.as_str()),
        "groups": groups,
        "defaults": {"paragraph": st.default_paragraph, "character": st.default_character},
    }))
}
