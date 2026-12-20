//! `style.sort` (Sort By Name in the style panels' menus) and `style.group` for cell and table
//! styles.

use designcraft_doc::{
    BASIC_GRAPHICS_FRAME, BASIC_PARAGRAPH, BASIC_TABLE, BASIC_TEXT_FRAME, Document, NO_CELL_STYLE, NO_CHAR_STYLE, NO_OBJECT_STYLE, NO_PARA_STYLE,
    NO_TABLE_STYLE, Styles,
};

use super::{Result, Session, Value, bad, json, str_param};
use crate::cmd::table::{check_renames_no_loop, rename_cell_style, rename_table_style};

#[derive(Clone, Copy)]
enum Kind {
    Paragraph,
    Character,
    Object,
    Cell,
    Table,
}

/// Whether `name` is one of the built-in styles of kind `k`. A loaded document may hold other
/// names in brackets; those are ordinary styles.
fn is_built_in(k: Kind, name: &str) -> bool {
    let built_in: &[&str] = match k {
        Kind::Paragraph => &[NO_PARA_STYLE, BASIC_PARAGRAPH],
        Kind::Character => &[NO_CHAR_STYLE],
        Kind::Object => &[NO_OBJECT_STYLE, BASIC_GRAPHICS_FRAME, BASIC_TEXT_FRAME],
        Kind::Cell => &[NO_CELL_STYLE],
        Kind::Table => &[BASIC_TABLE, NO_TABLE_STYLE],
    };
    built_in.contains(&name)
}

fn names(st: &Styles, k: Kind) -> Vec<&str> {
    match k {
        Kind::Paragraph => st.paragraph.iter().map(|x| x.name.as_str()).collect(),
        Kind::Character => st.character.iter().map(|x| x.name.as_str()).collect(),
        Kind::Object => st.object.iter().map(|x| x.name.as_str()).collect(),
        Kind::Cell => st.cell.iter().map(|x| x.name.as_str()).collect(),
        Kind::Table => st.table.iter().map(|x| x.name.as_str()).collect(),
    }
}

/// The sorted order as indices into `names` of kind `k`: built-ins first in their current order,
/// then ungrouped styles, then each group (`Group/Name`) with its styles among themselves. Names
/// compare lowercased, ties by bytes.
fn sorted(k: Kind, names: &[&str]) -> Vec<usize> {
    let (mut order, mut rest): (Vec<usize>, Vec<usize>) = (0..names.len()).partition(|&i| is_built_in(k, names[i]));
    rest.sort_by_cached_key(|&i| {
        let name = names[i];
        let (group, base) = name.rsplit_once('/').unwrap_or(("", name));
        (group.to_lowercase(), group, base.to_lowercase(), name)
    });
    order.extend(rest);
    order
}

fn reorder<T>(v: &mut Vec<T>, order: &[usize]) {
    let mut slots: Vec<Option<T>> = std::mem::take(v).into_iter().map(Some).collect();
    *v = order.iter().filter_map(|&i| slots.get_mut(i).and_then(Option::take)).collect();
}

/// `style.sort {kind}` → `{order}`: one undo step, none when the list is already in order.
pub(super) fn sort(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.sort";
    let kind = match p.get("kind") {
        Some(Value::String(k)) => match k.as_str() {
            "paragraph" => Kind::Paragraph,
            "character" => Kind::Character,
            "object" => Kind::Object,
            "cell" => Kind::Cell,
            "table" => Kind::Table,
            k => return Err(bad(ID, format!("unknown kind `{k}`"))),
        },
        Some(v) => return Err(bad(ID, format!("unknown kind `{v}`"))),
        None => return Err(bad(ID, "missing kind")),
    };
    let order = sorted(kind, &names(&s.doc()?.doc.styles, kind));
    if order.iter().enumerate().all(|(i, &j)| i == j) {
        return Ok(json!({"order": names(&s.doc()?.doc.styles, kind)}));
    }
    s.edit(|d, _| {
        let st = d.styles_mut();
        match kind {
            Kind::Paragraph => reorder(&mut st.paragraph, &order),
            Kind::Character => reorder(&mut st.character, &order),
            Kind::Object => reorder(&mut st.object, &order),
            Kind::Cell => reorder(&mut st.cell, &order),
            Kind::Table => reorder(&mut st.table, &order),
        }
        Ok(json!({"order": names(&d.styles, kind)}))
    })
}

/// `style.group` with `kind: cell | table`: the styles take the names `group/<name>`, and every
/// use follows the rename (cell style regions of table styles, cells, tables).
pub(super) fn group_table_styles(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.group";
    let (cell, kind) = match str_param(p, "kind") {
        Some("cell") => (true, Kind::Cell),
        Some("table") => (false, Kind::Table),
        k => return Err(bad(ID, format!("unknown kind `{}`", k.unwrap_or("")))),
    };
    let names: Vec<String> =
        p.get("names").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let group = str_param(p, "group").unwrap_or("").trim_matches('/').to_string();
    // A name starting with "[" would read as a built-in style.
    if group.starts_with('[') {
        return Err(bad(ID, "a group name can't start with `[`"));
    }
    let taken = move |d: &Document, x: &str| {
        if cell { d.styles.cell.iter().any(|c| c.name == x) } else { d.styles.table.iter().any(|t| t.name == x) }
    };
    let catalog = move |d: &Document| -> Vec<(String, Option<String>)> {
        if cell {
            d.styles.cell.iter().map(|c| (c.name.clone(), c.based_on.clone())).collect()
        } else {
            d.styles.table.iter().map(|t| (t.name.clone(), t.based_on.clone())).collect()
        }
    };
    s.edit(|d, _| {
        let before = catalog(d);
        let mut renamed = serde_json::Map::new();
        let mut moves = Vec::new();
        for n in &names {
            if is_built_in(kind, n) {
                return Err(bad(ID, format!("`{n}` is built in")));
            }
            if !taken(d, n) {
                return Err(bad(ID, format!("no style `{n}`")));
            }
            let base = n.rsplit('/').next().unwrap_or(n);
            let to = if group.is_empty() { base.to_string() } else { format!("{group}/{base}") };
            // An empty name means no style on a cell and [Basic Table] on a table.
            if to.is_empty() {
                return Err(bad(ID, format!("`{n}` has no name outside its group")));
            }
            if to != *n {
                if to.starts_with('[') {
                    return Err(bad(ID, format!("`{n}` can't move to `{to}`: a name starting with `[` reads as a built-in style")));
                }
                let to = Styles::unique_name(|x| taken(d, x), &to);
                if cell {
                    rename_cell_style(d, n, &to);
                } else {
                    rename_table_style(d, n, &to);
                }
                renamed.insert(n.clone(), json!(to));
                moves.push((n.clone(), to));
            }
        }
        check_renames_no_loop(ID, &moves, &before, &catalog(d))?;
        Ok(json!({"renamed": renamed}))
    })
}
