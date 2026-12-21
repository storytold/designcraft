//! What the style commands share across the five kinds: the `kind` and group path params, and the
//! one rename every kind's styles go through.

use designcraft_doc::{Document, StyleKind, check_group_path, group_of, leaf_of};

use super::{Result, Session, Value, bad};

/// `p.kind` as a style kind.
pub(crate) fn kind_param(cmd: &str, p: &Value) -> Result<StyleKind> {
    match p.get("kind") {
        Some(Value::String(k)) => StyleKind::parse(k).ok_or_else(|| bad(cmd, format!("unknown kind `{k}`"))),
        Some(v) => Err(bad(cmd, format!("unknown kind `{v}`"))),
        None => Err(bad(cmd, "missing kind")),
    }
}

/// Whether `name` can name a style: a name with "/" sits in the group before its last "/", which must be a group name,
/// and its leaf after it must not be blank. The error is the reason.
pub(crate) fn check_style_name(name: &str) -> std::result::Result<(), String> {
    if !name.contains('/') {
        return Ok(());
    }
    if leaf_of(name).trim().is_empty() {
        return Err(format!("`{name}` can't name a style: its name after the last \"/\" is empty"));
    }
    let group = group_of(name);
    check_group_path(group).map_err(|reason| format!("`{name}` can't name a style: its group `{group}` is not a group name: {reason}"))
}

/// `p[key]` as a group path: absent, null or "" is the root, anything else must be a group name.
pub(crate) fn group_path_param(cmd: &str, p: &Value, key: &str) -> Result<String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(g)) if g.is_empty() => Ok(String::new()),
        Some(Value::String(g)) => {
            check_group_path(g).map_err(|reason| bad(cmd, format!("`{g}` is not a group name: {reason}")))?;
            Ok(g.clone())
        }
        Some(v) => Err(bad(cmd, format!("`{key}` must be a group path, not {v}"))),
    }
}

/// `p[key]` as a list of names; absent or null is none. Anything but a list of strings is
/// refused whole, so a call never acts on part of what it named.
pub(crate) fn names_param(cmd: &str, p: &Value, key: &str) -> Result<Vec<String>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(cmd, format!("`{key}` must be a list of names, not {v} among them"))))
            .collect(),
        Some(v) => Err(bad(cmd, format!("`{key}` must be a list of names, not {v}"))),
    }
}

/// Refuses a `style.*.edit` whose `rename` would rename built-in style `name`, with the one
/// message every kind gives. Runs before a kind's other refusals of its built-ins, so a rename of
/// [None] says why the name stays.
pub(crate) fn refuse_builtin_rename(cmd: &str, p: &Value, kind: StyleKind, name: &str) -> Result<()> {
    let renames = p.get("rename").and_then(Value::as_str).map(str::trim).is_some_and(|r| r != name);
    if renames && kind.is_builtin(name) {
        return Err(bad(cmd, format!("`{name}` is built in and can't be renamed")));
    }
    Ok(())
}

/// Rename style `from` of `kind` to `to` everywhere it's used: other styles, text, cells, tables,
/// items, defaults and Export Tagging. Built-in styles keep their names, and no style takes a
/// built-in name, a bracketed one (except object styles) or one already taken. The caret's pending character style is the session's; callers
/// follow it with [`follow_at_caret`].
pub(crate) fn rename_style_of(doc: &mut Document, kind: StyleKind, from: &str, to: &str) -> std::result::Result<(), String> {
    if kind.is_builtin(from) {
        return Err(format!("`{from}` is built in and can't be renamed"));
    }
    // A custom object style may keep a bracketed name; no other style takes one.
    if to.is_empty() || kind.is_builtin(to) || (kind != StyleKind::Object && to.starts_with('[')) {
        return Err(format!("can't rename to `{to}`"));
    }
    if !doc.styles.has(kind, from) {
        return Err(format!("no {} style `{from}`", kind.label()));
    }
    if doc.styles.has(kind, to) {
        return Err(format!("a {} style named `{to}` already exists", kind.label()));
    }
    match kind {
        StyleKind::Paragraph => super::paragraph::rename_style(doc, true, from, to),
        StyleKind::Character => super::paragraph::rename_style(doc, false, from, to),
        StyleKind::Object => super::object::rename_object_style(doc, from, to),
        StyleKind::Cell => crate::cmd::table::rename_cell_style(doc, from, to),
        StyleKind::Table => crate::cmd::table::rename_table_style(doc, from, to),
    }
    // The text kinds move their own tagging; any other kind's follows here.
    if !matches!(kind, StyleKind::Paragraph | StyleKind::Character) {
        let key = |n: &str| format!("{}:{n}", kind.tag_prefix());
        let tags = &mut doc.styles_mut().export_tags;
        tags.remove(&key(to));
        if let Some(tag) = tags.remove(&key(from)) {
            tags.insert(key(to), tag);
        }
    }
    Ok(())
}

/// [`rename_style_of`] for a name a caller gave (`style.*.edit`'s `rename`), which must also pass
/// [`check_style_name`]. Names from a file keep their shape: they go through [`rename_style_of`].
pub(crate) fn rename_style_to(doc: &mut Document, kind: StyleKind, from: &str, to: &str) -> std::result::Result<(), String> {
    check_style_name(to)?;
    rename_style_of(doc, kind, from, to)
}

/// A character style waiting at the caret follows its rename (`renamed`: old name → new name).
pub(crate) fn follow_at_caret(s: &mut Session, kind: StyleKind, renamed: &serde_json::Map<String, Value>) {
    if kind != StyleKind::Character {
        return;
    }
    for (from, to) in renamed {
        if let Some(to) = to.as_str() {
            crate::cmd::text::rename_typing_char_style(s, from, to);
        }
    }
}
