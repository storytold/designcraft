//! Style kinds and style groups.
//!
//! A style's group is the part of its name before the last "/" (`Heads/Display/Title` is in group
//! `Heads/Display`); the rest is its leaf name. Groups also exist with no style in them, stored in
//! [`StyleGroups`]. Built-in styles (names in brackets) sit outside every group.

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use super::{BASIC_TABLE, NO_CELL_STYLE, NO_OBJECT_STYLE, NO_PARA_STYLE, NO_TABLE_STYLE, Styles, is_builtin_object_style};
use crate::story::{BASIC_PARAGRAPH, NO_CHAR_STYLE};

/// At most this many levels in a group path (the IDML writer nests no deeper).
pub const MAX_GROUP_DEPTH: usize = 32;

/// The longest group name (one level of a path), in characters.
const MAX_GROUP_NAME: usize = 255;

/// The five kinds of style the style panels list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StyleKind {
    Paragraph,
    Character,
    Object,
    Cell,
    Table,
}

impl StyleKind {
    pub const ALL: [StyleKind; 5] = [StyleKind::Paragraph, StyleKind::Character, StyleKind::Object, StyleKind::Cell, StyleKind::Table];

    /// The id commands take as `kind`.
    pub fn id(self) -> &'static str {
        match self {
            StyleKind::Paragraph => "paragraph",
            StyleKind::Character => "character",
            StyleKind::Object => "object",
            StyleKind::Cell => "cell",
            StyleKind::Table => "table",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }

    /// The kind's English name in messages ("paragraph style `Body`").
    pub fn label(self) -> &'static str {
        self.id()
    }

    /// Whether `name` is one of the styles every document starts with. Every bracketed paragraph
    /// or character style name is built in; object, cell and table styles in brackets can be
    /// custom ones a loaded document brought.
    pub fn is_builtin(self, name: &str) -> bool {
        match self {
            StyleKind::Paragraph | StyleKind::Character => name.starts_with('['),
            StyleKind::Object => is_builtin_object_style(name),
            StyleKind::Cell => name == NO_CELL_STYLE,
            StyleKind::Table => name == BASIC_TABLE || name == NO_TABLE_STYLE,
        }
    }

    /// The style that means "no style" as a replacement.
    pub fn plain(self) -> &'static str {
        match self {
            StyleKind::Paragraph => NO_PARA_STYLE,
            StyleKind::Character => NO_CHAR_STYLE,
            StyleKind::Object => NO_OBJECT_STYLE,
            StyleKind::Cell => NO_CELL_STYLE,
            StyleKind::Table => BASIC_TABLE,
        }
    }

    /// The replacement a deleted style's uses take when none is named.
    pub fn default_replacement(self) -> &'static str {
        match self {
            StyleKind::Paragraph => BASIC_PARAGRAPH,
            StyleKind::Character => NO_CHAR_STYLE,
            StyleKind::Object => NO_OBJECT_STYLE,
            StyleKind::Cell => NO_CELL_STYLE,
            StyleKind::Table => BASIC_TABLE,
        }
    }

    /// The prefix of the kind's keys in `Styles::export_tags` (`p:Name`).
    pub fn tag_prefix(self) -> &'static str {
        match self {
            StyleKind::Paragraph => "p",
            StyleKind::Character => "c",
            StyleKind::Object => "o",
            StyleKind::Cell => "cs",
            StyleKind::Table => "ts",
        }
    }
}

/// Group paths that exist even with no style in them, per kind, in creation order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StyleGroups {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paragraph: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub character: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub object: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cell: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub table: Vec<String>,
}

impl StyleGroups {
    pub fn is_empty(&self) -> bool {
        StyleKind::ALL.into_iter().all(|k| self.of(k).is_empty())
    }

    pub fn of(&self, kind: StyleKind) -> &Vec<String> {
        match kind {
            StyleKind::Paragraph => &self.paragraph,
            StyleKind::Character => &self.character,
            StyleKind::Object => &self.object,
            StyleKind::Cell => &self.cell,
            StyleKind::Table => &self.table,
        }
    }

    pub fn of_mut(&mut self, kind: StyleKind) -> &mut Vec<String> {
        match kind {
            StyleKind::Paragraph => &mut self.paragraph,
            StyleKind::Character => &mut self.character,
            StyleKind::Object => &mut self.object,
            StyleKind::Cell => &mut self.cell,
            StyleKind::Table => &mut self.table,
        }
    }

    /// Store `path` unless it already is.
    pub fn add(&mut self, kind: StyleKind, path: &str) {
        let paths = self.of_mut(kind);
        if !paths.iter().any(|p| p == path) {
            paths.push(path.to_string());
        }
    }

    /// Stored group `from` and every stored group under it take the path under `to`; a path that
    /// would land on one already stored is dropped.
    pub fn move_tree(&mut self, kind: StyleKind, from: &str, to: &str) {
        let paths = std::mem::take(self.of_mut(kind));
        for p in paths {
            let p = path_under(&p, from).map_or(p.clone(), |rest| format!("{to}{rest}"));
            self.add(kind, &p);
        }
    }

    /// Forget stored group `path` and every stored group under it.
    pub fn remove_tree(&mut self, kind: StyleKind, path: &str) {
        self.of_mut(kind).retain(|p| path_under(p, path).is_none());
    }
}

/// The rest of group or style path `path` after group `root` ("" or "/…") when `path` is `root` or
/// inside it.
pub fn path_under<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    let rest = path.strip_prefix(root)?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// One group in [`Styles::group_tree`]: its styles (full names) in list order, then its subgroups
/// by name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleGroupNode {
    /// The group's full path; "" for the root.
    pub path: String,
    /// The last level of the path; "" for the root.
    pub name: String,
    pub styles: Vec<String>,
    pub groups: Vec<StyleGroupNode>,
}

/// The group of style or group `name`: everything before its last "/", or "" at the root.
pub fn group_of(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |(g, _)| g)
}

/// The last level of `name`: everything after its last "/".
pub fn leaf_of(name: &str) -> &str {
    name.rsplit_once('/').map_or(name, |(_, l)| l)
}

/// Whether `path` names a group: one or more levels joined by "/", each 1 to 255 characters with
/// no space at either end and not starting with "[", at most [`MAX_GROUP_DEPTH`] levels. The
/// error is the reason. The root ("") is not a group name.
pub fn check_group_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("it is empty".into());
    }
    if path.split('/').count() > MAX_GROUP_DEPTH {
        return Err(format!("groups nest at most {MAX_GROUP_DEPTH} levels deep"));
    }
    for level in path.split('/') {
        if level.is_empty() {
            return Err("a level is empty".into());
        }
        if level.trim() != level {
            return Err("a level starts or ends with a space".into());
        }
        if level.chars().count() > MAX_GROUP_NAME {
            return Err(format!("a level is longer than {MAX_GROUP_NAME} characters"));
        }
        if level.starts_with('[') {
            return Err("a level starts with `[`, which marks built-in styles".into());
        }
    }
    Ok(())
}

impl Styles {
    /// The names of the kind's styles, in list order.
    pub fn names(&self, kind: StyleKind) -> Vec<&str> {
        match kind {
            StyleKind::Paragraph => self.paragraph.iter().map(|s| s.name.as_str()).collect(),
            StyleKind::Character => self.character.iter().map(|s| s.name.as_str()).collect(),
            StyleKind::Object => self.object.iter().map(|s| s.name.as_str()).collect(),
            StyleKind::Cell => self.cell.iter().map(|s| s.name.as_str()).collect(),
            StyleKind::Table => self.table.iter().map(|s| s.name.as_str()).collect(),
        }
    }

    pub fn has(&self, kind: StyleKind, name: &str) -> bool {
        self.names(kind).contains(&name)
    }

    /// Every group path of the kind: stored ones, those of style names and their ancestors, in
    /// [`Self::group_tree`] order (depth first).
    pub fn groups_of(&self, kind: StyleKind) -> Vec<String> {
        fn walk(n: &StyleGroupNode, out: &mut Vec<String>) {
            for g in &n.groups {
                out.push(g.path.clone());
                walk(g, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.group_tree(kind), &mut out);
        out
    }

    /// The kind's styles as a tree of groups. At each level: styles in list order, then subgroups
    /// by name, case-insensitive (ties by bytes), as `style.sort` orders them. Built-in styles and
    /// styles whose group isn't a group name ([`check_group_path`]) sit at the root.
    pub fn group_tree(&self, kind: StyleKind) -> StyleGroupNode {
        let names = self.names(kind);
        let mut paths: BTreeSet<&str> = BTreeSet::new();
        let mut styles_in: HashMap<&str, Vec<String>> = HashMap::new();
        for &n in &names {
            let g = if kind.is_builtin(n) { "" } else { group_of(n) };
            let g = if g.is_empty() || check_group_path(g).is_ok() { g } else { "" };
            styles_in.entry(g).or_default().push(n.to_string());
            add_with_ancestors(&mut paths, g);
        }
        for g in self.groups.of(kind) {
            if check_group_path(g).is_ok() {
                add_with_ancestors(&mut paths, g);
            }
        }
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for &p in &paths {
            children.entry(group_of(p)).or_default().push(p);
        }
        for list in children.values_mut() {
            list.sort_by_cached_key(|p| (leaf_of(p).to_lowercase(), leaf_of(p).to_string()));
        }
        build(String::new(), &children, &mut styles_in)
    }
}

/// Add `path` and each of its ancestors (not the root).
fn add_with_ancestors<'a>(paths: &mut BTreeSet<&'a str>, mut path: &'a str) {
    while !path.is_empty() && paths.insert(path) {
        path = group_of(path);
    }
}

/// The node for `path`. Paths nest at most [`MAX_GROUP_DEPTH`] deep, so the recursion is bounded.
fn build(path: String, children: &HashMap<&str, Vec<&str>>, styles_in: &mut HashMap<&str, Vec<String>>) -> StyleGroupNode {
    let groups = children.get(path.as_str()).map_or_else(Vec::new, |subs| subs.iter().map(|p| build(p.to_string(), children, styles_in)).collect());
    StyleGroupNode { name: leaf_of(&path).to_string(), styles: styles_in.remove(path.as_str()).unwrap_or_default(), groups, path }
}
